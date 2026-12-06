//! Pre-LLM semantic router backed by the local resident `Qwen3-Embedding-0.6B`
//! server (`yuos-embed.service`).
//!
//! Runs in ~20–40 ms before the first cloud LLM call:
//! 1. **App launch fast path**: unambiguous single-step app launch requests
//!    ("打开终端", "open terminal", "帮我打开计算器") bypass the cloud LLM
//!    completely and run `yu_open_app` immediately.
//! 2. **Deferred MCP tool pre-routing**: ranks visible deferred App MCP tools
//!    against the user prompt and injects the Top-3 exact schemas into Turn-1
//!    context so the LLM invokes `yu_tool_call` directly without burning 1–2
//!    cloud turns on `yu_tool_search` and `yu_tool_describe`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::agent::tools::exposure::ToolExposureContext;
use crate::agent::tools::progressive::CatalogEntry;
use crate::agent::tools::registry::{ToolProjection, ToolRegistry};
use crate::apps::desktop_index::{self, DesktopAppEntry};
use crate::model::tasks::llama_embed::{embed_resident_fast, HIDDEN_SIZE, MODEL_NAME};

const CACHE_VERSION: u32 = 1;
const POSITIVE_INTENT_THRESHOLD: f32 = 0.56;
const INTENT_MARGIN: f32 = 0.06;
const EXPLICIT_VERB_MIN_POS: f32 = 0.55;
const EXPLICIT_VERB_MAX_NEG_LEAD: f32 = 0.03;
const APP_SEMANTIC_THRESHOLD: f32 = 0.58;
const APP_SEMANTIC_MARGIN: f32 = 0.04;
const TOOL_MATCH_THRESHOLD: f32 = 0.44;
const SKILL_MATCH_THRESHOLD: f32 = 0.50;
const SKILL_TRIGGER_BOOST: f32 = 0.12;
const MAX_PREROUTED_TOOLS: usize = 3;
const MAX_PREROUTED_SCHEMA_CHARS: usize = 1200;
const MAX_PREROUTED_SKILL_CHARS: usize = 2000;
const SYNC_WARMUP_MAX_ITEMS: usize = 24;
const EMBED_CHUNK_SIZE: usize = 16;

static BACKGROUND_WARMING: AtomicBool = AtomicBool::new(false);

const POS_LAUNCH_ANCHORS: &[&str] = &[
    "打开应用",
    "启动软件",
    "帮我打开一个程序",
    "打开工具软件",
    "open an application",
    "launch an app",
    "start a desktop program",
];

const NEG_NON_LAUNCH_ANCHORS: &[&str] = &[
    "查询今天天气或新闻",
    "查看我的邮件或日程安排",
    "排查电脑故障或报错原因",
    "调整屏幕亮度、音量或系统设置",
    "回答问题、写代码或闲聊",
    "check weather, email, calendar, or files",
    "troubleshoot a failure or error",
    "adjust screen brightness, volume, or system settings",
    "answer a general question or write code",
];

pub(crate) enum RouteDecision {
    FastOpenApp {
        query: String,
        display_name: String,
    },
    PreRoutedTools {
        discovery_text: String,
    },
    PassThrough,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct RouterVectorCache {
    version: u32,
    model: String,
    /// `key -> (content_hash, normalized_embedding)`
    vectors: BTreeMap<String, (String, Vec<f32>)>,
}

fn cache_path() -> PathBuf {
    let home = crate::paths::current_home_override()
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    home.join(".cache/yuos/semantic-router-v1.json")
}

fn load_cache() -> RouterVectorCache {
    let path = cache_path();
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return RouterVectorCache {
            version: CACHE_VERSION,
            model: MODEL_NAME.to_string(),
            vectors: BTreeMap::new(),
        };
    };
    match serde_json::from_str::<RouterVectorCache>(&raw) {
        Ok(c) if c.version == CACHE_VERSION && c.model == MODEL_NAME => c,
        _ => RouterVectorCache {
            version: CACHE_VERSION,
            model: MODEL_NAME.to_string(),
            vectors: BTreeMap::new(),
        },
    }
}

fn save_cache(cache: &RouterVectorCache) {
    let path = cache_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
    if let Ok(data) = serde_json::to_vec(cache) {
        if std::fs::write(&tmp, data).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

fn hash_text(text: &str) -> String {
    crate::crypto::sha256_hex(text.as_bytes())[..16].to_string()
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() {
        return 0.0;
    }
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}

/// Ensure all `(key, text)` items have up-to-date embeddings in `cache`.
/// Small deltas (`<= 24`, e.g. anchors or newly installed apps) warm inline;
/// large cold caches (e.g. 300+ MCP tools on first boot) warm in a background
/// task so Turn 1 is never stalled.
async fn ensure_cached(cache: &mut RouterVectorCache, items: &[(String, String)]) -> bool {
    let mut missing: Vec<(String, String, String)> = Vec::new();
    for (key, text) in items {
        let h = hash_text(text);
        let hit = cache
            .vectors
            .get(key)
            .is_some_and(|(saved_h, vec)| saved_h == &h && vec.len() == HIDDEN_SIZE);
        if !hit {
            missing.push((key.clone(), h, text.clone()));
        }
    }
    if missing.is_empty() {
        return true;
    }
    if missing.len() > SYNC_WARMUP_MAX_ITEMS {
        if BACKGROUND_WARMING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
        {
            tokio::spawn(async move {
                let mut bg_cache = load_cache();
                for chunk in missing.chunks(EMBED_CHUNK_SIZE) {
                    let texts: Vec<String> = chunk.iter().map(|(_, _, t)| t.clone()).collect();
                    let Some(vecs) = embed_resident_fast(&texts).await else {
                        break;
                    };
                    for ((key, h, _), vec) in chunk.iter().zip(vecs.into_iter()) {
                        bg_cache.vectors.insert(key.clone(), (h.clone(), vec));
                    }
                    // Persist per chunk so short-lived per-task workers make
                    // durable warm-up progress even if they exit before all
                    // 300+ tools finish embedding.
                    save_cache(&bg_cache);
                }
                BACKGROUND_WARMING.store(false, Ordering::Release);
            });
        }
        return items.iter().any(|(k, _)| cache.vectors.contains_key(k));
    }
    let mut changed = false;
    for chunk in missing.chunks(EMBED_CHUNK_SIZE) {
        let texts: Vec<String> = chunk.iter().map(|(_, _, t)| t.clone()).collect();
        let Some(vecs) = embed_resident_fast(&texts).await else {
            if changed {
                save_cache(cache);
            }
            return false;
        };
        for ((key, h, _), vec) in chunk.iter().zip(vecs.into_iter()) {
            cache.vectors.insert(key.clone(), (h.clone(), vec));
            changed = true;
        }
    }
    if changed {
        save_cache(cache);
    }
    true
}

/// Conservative lexical pre-filter for the app-launch fast path:
/// rejects questions, multi-step prompts, URLs, troubleshooting, and long requests.
fn eligible_for_fast_app_launch(prompt: &str) -> bool {
    let t = prompt.trim();
    if t.is_empty() || t.chars().count() > 48 {
        return false;
    }
    let lower = t.to_lowercase();
    const DISQUALIFIERS: &[&str] = &[
        "?", "？", "\n", "http://", "https://", "www.", ".com", ".org", ".cn", ".io",
        "官网", "网页", "网站", "搜索", "查一下", "看看", "为什么", "怎么", "打不开",
        "报错", "卡", "安装", "卸载", "删除", "关闭", "关掉", "杀掉", "重启", "然后",
        "并且", "顺便", "同时", "天气", "邮件", "日历", "提醒", "定时",
        "why ", "how ", "can't", "cannot", "install", "uninstall", "close ", "kill ",
        "fix ", "search ", " and ", " then ", "http",
    ];
    if DISQUALIFIERS.iter().any(|d| lower.contains(d)) {
        return false;
    }
    // Reject multi-clause comma sentences (e.g. "打开浏览器，登录GitHub").
    if t.contains('，') || t.contains(',') || t.contains('；') || t.contains(';') {
        return false;
    }
    true
}

fn strip_launch_prefix(prompt: &str) -> String {
    let mut s = prompt.trim().trim_end_matches(['。', '.', '!', '！']).trim();
    let prefixes = [
        "请帮我", "帮我", "请给我", "给我", "麻烦", "请",
        "打开一下", "打开", "启动一下", "启动", "运行一下", "运行", "开启",
        "please ", "can you ", "could you ", "open ", "launch ", "start ", "run ",
    ];
    loop {
        let lower = s.to_lowercase();
        let mut matched = false;
        for p in prefixes {
            if lower.starts_with(p) {
                s = s[p.len()..].trim();
                matched = true;
                break;
            }
        }
        if !matched {
            break;
        }
    }
    for extra in ["the ", "my ", "一下", "一个", "这个"] {
        if let Some(rest) = s.strip_prefix(extra) {
            s = rest.trim();
        }
    }
    s.to_string()
}

fn app_descriptor_text(e: &DesktopAppEntry) -> String {
    let mut parts = vec![e.name.clone()];
    if !e.name_zh.is_empty() && e.name_zh != e.name {
        parts.push(e.name_zh.clone());
    }
    if !e.generic_name.is_empty() {
        parts.push(e.generic_name.clone());
    }
    if !e.comment.is_empty() {
        parts.push(e.comment.clone());
    }
    if !e.keywords.is_empty() {
        parts.push(e.keywords.join(" "));
    }
    parts.push(e.binary.clone());
    format!("open launch application app 打开 启动 应用: {}", parts.join(" | "))
}

fn tool_descriptor_text(entry: &CatalogEntry) -> String {
    let mut parts = vec![entry.descriptor.name.clone()];
    if let Some(server) = entry.disclosure.server.as_deref() {
        parts.push(server.to_string());
    }
    if !entry.disclosure.tags.is_empty() {
        parts.push(entry.disclosure.tags.join(" "));
    }
    let desc: String = entry.descriptor.description.chars().take(240).collect();
    if !desc.is_empty() {
        parts.push(desc);
    }
    parts.join(" | ")
}

/// Run the pre-LLM semantic router using the resident `Qwen3-Embedding-0.6B` server.
pub(crate) async fn route(
    user_prompt: &str,
    tools: &ToolRegistry,
    exposure: &ToolExposureContext,
    projection: &ToolProjection,
) -> RouteDecision {
    let prompt = user_prompt.trim();
    if prompt.is_empty() {
        return RouteDecision::PassThrough;
    }

    // Single fast embedding call for the user prompt (~20–35 ms).
    // If resident `yuos-embed` is not running, returns None in <1 ms.
    let Some(mut prompt_vecs) = embed_resident_fast(&[prompt.to_string()]).await else {
        return RouteDecision::PassThrough;
    };
    let Some(prompt_vec) = prompt_vecs.pop() else {
        return RouteDecision::PassThrough;
    };

    let mut cache = load_cache();

    // 1. Fast App-Launch path
    if eligible_for_fast_app_launch(prompt) && tools.get_for(exposure, "yu_open_app").is_some() {
        let mut anchor_items = Vec::with_capacity(POS_LAUNCH_ANCHORS.len() + NEG_NON_LAUNCH_ANCHORS.len());
        for (i, a) in POS_LAUNCH_ANCHORS.iter().enumerate() {
            anchor_items.push((format!("anchor:pos:{i}"), (*a).to_string()));
        }
        for (i, a) in NEG_NON_LAUNCH_ANCHORS.iter().enumerate() {
            anchor_items.push((format!("anchor:neg:{i}"), (*a).to_string()));
        }
        if ensure_cached(&mut cache, &anchor_items).await {
            let best_pos = (0..POS_LAUNCH_ANCHORS.len())
                .filter_map(|i| cache.vectors.get(&format!("anchor:pos:{i}")).map(|(_, v)| dot(&prompt_vec, v)))
                .fold(f32::NEG_INFINITY, f32::max);
            let best_neg = (0..NEG_NON_LAUNCH_ANCHORS.len())
                .filter_map(|i| cache.vectors.get(&format!("anchor:neg:{i}")).map(|(_, v)| dot(&prompt_vec, v)))
                .fold(f32::NEG_INFINITY, f32::max);

            tracing::debug!(
                best_pos,
                best_neg,
                margin = best_pos - best_neg,
                "semantic_router: app-launch intent score"
            );

            let stripped = strip_launch_prefix(prompt);
            let has_explicit_verb = !stripped.is_empty()
                && stripped.len() < prompt.trim().len();
            let intent_ok_exact = has_explicit_verb
                && best_pos >= EXPLICIT_VERB_MIN_POS
                && (best_pos + EXPLICIT_VERB_MAX_NEG_LEAD) >= best_neg;
            let intent_ok_semantic =
                best_pos >= POSITIVE_INTENT_THRESHOLD && (best_pos - best_neg) >= INTENT_MARGIN;

            if intent_ok_exact || intent_ok_semantic {
                let apps = desktop_index::load_index();
                // First try exact/alias match on the stripped app name.
                if !stripped.is_empty() {
                    if let Some(entry) = desktop_index::find_best_match(&apps, &stripped) {
                        let display_name = preferred_app_display(entry, prompt);
                        return RouteDecision::FastOpenApp {
                            query: entry.app_id.clone(),
                            display_name,
                        };
                    }
                }
                // Otherwise match semantically across all indexed desktop apps.
                if intent_ok_semantic && !apps.is_empty() {
                    let app_items: Vec<(String, String)> = apps
                        .iter()
                        .map(|e| (format!("app:{}", e.app_id), app_descriptor_text(e)))
                        .collect();
                    if ensure_cached(&mut cache, &app_items).await {
                        let query_for_app = if !stripped.is_empty() {
                            embed_resident_fast(&[stripped.clone()])
                                .await
                                .and_then(|mut v| v.pop())
                                .unwrap_or_else(|| prompt_vec.clone())
                        } else {
                            prompt_vec.clone()
                        };
                        let mut scored: Vec<(f32, &DesktopAppEntry)> = apps
                            .iter()
                            .filter_map(|e| {
                                cache
                                    .vectors
                                    .get(&format!("app:{}", e.app_id))
                                    .map(|(_, v)| (dot(&query_for_app, v), e))
                            })
                            .collect();
                        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
                        if let Some((top1, entry)) = scored.first().copied() {
                            let top2 = scored.get(1).map(|(s, _)| *s).unwrap_or(0.0);
                            tracing::debug!(
                                app = %entry.app_id,
                                top1,
                                top2,
                                "semantic_router: semantic app match"
                            );
                            if top1 >= APP_SEMANTIC_THRESHOLD && (top1 - top2) >= APP_SEMANTIC_MARGIN {
                                let display_name = preferred_app_display(entry, prompt);
                                return RouteDecision::FastOpenApp {
                                    query: entry.app_id.clone(),
                                    display_name,
                                };
                            }
                        }
                    }
                }
            }
        }
    }

    // 2. Deferred App MCP tool pre-routing + Skill / App-card pre-routing
    //    (both reuse `prompt_vec` — 0 extra embedding calls!)
    let mut sections: Vec<String> = Vec::new();

    if let Some(skill_text) = match_skill_card(&mut cache, prompt, &prompt_vec).await {
        sections.push(skill_text);
    }

    let deferred = projection.deferred_entries();
    if !deferred.is_empty() {
        let tool_items: Vec<(String, String)> = deferred
            .iter()
            .map(|entry| {
                (
                    format!("tool:{}", entry.descriptor.name),
                    tool_descriptor_text(entry),
                )
            })
            .collect();
        if ensure_cached(&mut cache, &tool_items).await {
            let mut ranked: Vec<(f32, &CatalogEntry)> = deferred
                .iter()
                .filter_map(|entry| {
                    cache
                        .vectors
                        .get(&format!("tool:{}", entry.descriptor.name))
                        .map(|(_, v)| (dot(&prompt_vec, v), entry))
                })
                .filter(|(score, _)| *score >= TOOL_MATCH_THRESHOLD)
                .collect();
            ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
            ranked.truncate(MAX_PREROUTED_TOOLS);

            if !ranked.is_empty() {
                let mut rendered = Vec::with_capacity(ranked.len());
                for (score, entry) in &ranked {
                    let schema_str =
                        serde_json::to_string(&entry.descriptor.input_schema).unwrap_or_default();
                    let schema_val: Value = if schema_str.len() <= MAX_PREROUTED_SCHEMA_CHARS {
                        entry.descriptor.input_schema.clone()
                    } else {
                        json!({"note": "schema omitted for size; call yu_tool_describe if needed"})
                    };
                    let desc: String = entry.descriptor.description.chars().take(200).collect();
                    rendered.push(json!({
                        "name": entry.descriptor.name,
                        "score": ((score * 1000.0).round() / 1000.0),
                        "description": desc,
                        "input_schema": schema_val,
                    }));
                }
                let payload = serde_json::to_string_pretty(&rendered).unwrap_or_default();
                sections.push(format!(
                    "Pre-matched deferred App tools from local semantic router (invoke directly via \
                     `yu_tool_call` with `name` and `arguments` on Turn 1 without calling `yu_tool_search` \
                     or `yu_tool_describe` first if one fits; ignore if none fit):\n{payload}"
                ));
            }
        }
    }

    if sections.is_empty() {
        return RouteDecision::PassThrough;
    }

    RouteDecision::PreRoutedTools {
        discovery_text: sections.join("\n\n"),
    }
}

struct RoutableSkillCard {
    key: String,
    label: String,
    descriptor: String,
    triggers: Vec<String>,
    body: String,
}

fn skill_descriptor_text(name: &str, description: Option<&str>, triggers: &[String]) -> String {
    let mut parts = vec![name.to_string()];
    if let Some(desc) = description.filter(|d| !d.trim().is_empty()) {
        parts.push(desc.trim().to_string());
    }
    if !triggers.is_empty() {
        parts.push(triggers.join(" "));
    }
    parts.join(" | ")
}

fn collect_routable_skill_cards() -> Vec<RoutableSkillCard> {
    let loaded = crate::agent::skills::loader::load_default();
    let mut cards = Vec::new();
    for skill in loaded.skills.values() {
        if !skill.manifest.triggers.is_empty() && !skill.body.trim().is_empty() {
            cards.push(RoutableSkillCard {
                key: format!("skill:{}", skill.id),
                label: skill.id.clone(),
                descriptor: skill_descriptor_text(
                    &skill.manifest.name,
                    skill.manifest.description.as_deref(),
                    &skill.manifest.triggers,
                ),
                triggers: skill.manifest.triggers.clone(),
                body: skill.body.chars().take(MAX_PREROUTED_SKILL_CHARS).collect(),
            });
        }
        let Ok(entries) = std::fs::read_dir(&skill.dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(file_name) = name.to_str() else {
                continue;
            };
            if file_name == "SKILL.md" || !file_name.ends_with(".md") {
                continue;
            }
            let Ok(raw) = skill.provenance.read_verified_text(file_name) else {
                continue;
            };
            let Ok(doc) = crate::agent::skills::manifest::parse(&raw) else {
                continue;
            };
            if doc.manifest.triggers.is_empty() || doc.body.trim().is_empty() {
                continue;
            }
            let stem = file_name.trim_end_matches(".md");
            cards.push(RoutableSkillCard {
                key: format!("skill:{}/{stem}", skill.id),
                label: format!("{}/{file_name}", skill.id),
                descriptor: skill_descriptor_text(
                    &doc.manifest.name,
                    doc.manifest.description.as_deref(),
                    &doc.manifest.triggers,
                ),
                triggers: doc.manifest.triggers,
                body: doc.body.chars().take(MAX_PREROUTED_SKILL_CHARS).collect(),
            });
        }
    }
    cards
}

async fn match_skill_card(
    cache: &mut RouterVectorCache,
    prompt: &str,
    prompt_vec: &[f32],
) -> Option<String> {
    let cards = collect_routable_skill_cards();
    if cards.is_empty() {
        return None;
    }
    let items: Vec<(String, String)> = cards
        .iter()
        .map(|c| (c.key.clone(), c.descriptor.clone()))
        .collect();
    if !ensure_cached(cache, &items).await {
        return None;
    }
    let prompt_lower = prompt.to_lowercase();
    let best = cards
        .iter()
        .filter_map(|card| {
            cache.vectors.get(&card.key).map(|(_, vec)| {
                let mut score = dot(prompt_vec, vec);
                if card
                    .triggers
                    .iter()
                    .any(|t| !t.trim().is_empty() && prompt_lower.contains(&t.to_lowercase()))
                {
                    score += SKILL_TRIGGER_BOOST;
                }
                (score, card)
            })
        })
        .filter(|(score, _)| *score >= SKILL_MATCH_THRESHOLD)
        .max_by(|a, b| a.0.total_cmp(&b.0));

    let (score, card) = best?;
    tracing::debug!(
        skill = %card.label,
        score,
        "semantic_router: pre-routed skill guide"
    );
    let rounded = (score * 1000.0).round() / 1000.0;
    Some(format!(
        "Pre-matched skill guide `{}` (score {rounded}) from local semantic router \
         (follow if it matches the user's task, ignore otherwise):\n{}",
        card.label,
        card.body.trim()
    ))
}

fn preferred_app_display(entry: &DesktopAppEntry, prompt: &str) -> String {
    let has_cjk = prompt.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
    if has_cjk && !entry.name_zh.trim().is_empty() {
        entry.name_zh.clone()
    } else if !entry.name.trim().is_empty() {
        entry.name.clone()
    } else {
        entry.app_id.clone()
    }
}

pub(crate) fn format_fast_open_reply(prompt: &str, display_name: &str) -> String {
    let has_cjk = prompt.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
    if has_cjk {
        format!("已打开 {display_name}。")
    } else {
        format!("Opened {display_name}.")
    }
}
