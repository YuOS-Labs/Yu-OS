//! Pre-LLM router. It runs before the first cloud LLM call:
//! 1. **App launch**: a request that says nothing but "open" and the exact name
//!    of an installed App ("打开终端", "打开我的终端", "open terminal") runs
//!    `yu_open_app` at once. This is a text comparison; similarity never starts an App.
//!    Live Voice asks the same before it starts a task: of a whole sentence
//!    (`yu open --asked`), and of half a sentence (`yu open --heard`), so the App
//!    is there before the user stops speaking.
//! 2. **Deferred MCP tool pre-routing**: the resident embedding model
//!    ranks visible deferred App MCP tools against the user prompt (under 0.1 s)
//!    and injects the Top-3 exact schemas into Turn-1 context so the LLM invokes
//!    `yu_tool_call` directly without burning 1–2 cloud turns on
//!    `yu_tool_search` and `yu_tool_describe`. The LLM decides whether one fits.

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
// Both thresholds depend on the embedding model. Of 40 Chinese requests, 39 keep
// their tool at 0.46; of 20 chat messages, 8 still get one.
const TOOL_MATCH_THRESHOLD: f32 = 0.46;
const SKILL_MATCH_THRESHOLD: f32 = 0.50;
const SKILL_TRIGGER_BOOST: f32 = 0.12;
const MAX_PREROUTED_TOOLS: usize = 3;
const MAX_PREROUTED_SCHEMA_CHARS: usize = 1200;
const MAX_PREROUTED_SKILL_CHARS: usize = 2000;
const SYNC_WARMUP_MAX_ITEMS: usize = 24;
const EMBED_CHUNK_SIZE: usize = 16;

static BACKGROUND_WARMING: AtomicBool = AtomicBool::new(false);

pub(crate) enum RouteDecision {
    OpenApp {
        app_id: String,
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
/// Small deltas (`<= 24`, e.g. a newly installed App's tools) warm inline;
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
                    for ((key, h, _), vec) in chunk.iter().zip(vecs) {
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
        for ((key, h, _), vec) in chunk.iter().zip(vecs) {
            cache.vectors.insert(key.clone(), (h.clone(), vec));
            changed = true;
        }
    }
    if changed {
        save_cache(cache);
    }
    true
}

/// What a request that only asks to open one App calls it: first as it was said, then without
/// the words people put around a name, because an App's own name may have one of them.
fn launch_names(prompt: &str) -> Vec<String> {
    const POLITE: &[&str] = &[
        "请", "你", "帮我", "给我", "麻烦", "please ", "can you ", "could you ",
    ];
    const OPEN: &[&str] = &[
        "打开", "启动", "运行", "open ", "launch ", "start ", "run ",
    ];
    const BEFORE: &[&str] = &["一下", "我的", "我", "这个", "那个", "the ", "my "];
    const AFTER: &[&str] = &["一下", "吧", " please"];
    let strip = |text: &str, prefixes: &[&str]| {
        prefixes
            .iter()
            .find_map(|prefix| text.strip_prefix(prefix))
            .map(|rest| rest.trim().to_string())
    };

    let mut text = prompt
        .trim()
        .trim_end_matches(['。', '.', '!', '！'])
        .trim()
        .to_lowercase();
    while let Some(rest) = strip(&text, POLITE) {
        text = rest;
    }
    if let Some(name) = text.strip_prefix('把').and_then(|rest| rest.strip_suffix("打开")) {
        text = format!("打开{name}");
    }
    let mut names = Vec::new();
    let mut name = strip(&text, OPEN);
    while let Some(said) = name.filter(|said| !said.is_empty()) {
        name = strip(&said, BEFORE).or_else(|| {
            AFTER
                .iter()
                .find_map(|word| said.strip_suffix(word))
                .map(|rest| rest.trim().to_string())
        });
        names.push(said);
    }
    names
}

/// The App a request asks to open, when it asks for nothing else.
fn named_app(prompt: &str) -> Option<DesktopAppEntry> {
    let names = launch_names(prompt);
    if names.is_empty() {
        return None;
    }
    let apps = desktop_index::load_index();
    names
        .iter()
        .find_map(|name| desktop_index::find_by_name(&apps, name))
        .cloned()
}

pub(crate) fn asked_app(prompt: &str) -> Option<String> {
    named_app(prompt).map(|app| app.app_id)
}

/// The App a request starts by opening, heard while the user is still speaking. Its name
/// must be complete, so there has to be more after it: "打开微信，给…" but not "打开微信读…".
pub(crate) fn heard_app(speech: &str) -> Option<String> {
    let names = launch_names(speech);
    if names.is_empty() {
        return None;
    }
    let apps = desktop_index::load_index();
    names.iter().find_map(|heard| app_before_more(&apps, heard))
}

fn app_before_more(apps: &[DesktopAppEntry], heard: &str) -> Option<String> {
    const MORE: &[&str] = &[
        "然后", "并", "再", "给", "把", "帮", "里", "上", "搜", "查", "找", "看", "播", "放", "发", "去",
        "and ", "then ", "to ",
    ];
    let goes_on = |rest: &str| {
        let more = rest.trim_start_matches(|c: char| c.is_whitespace() || "，,。.、；;：:！!".contains(c));
        let paused = !rest.trim_start().starts_with(more);
        !more.is_empty() && (paused || MORE.iter().any(|word| more.starts_with(word)))
    };
    apps.iter()
        .flat_map(|app| [&app.name, &app.name_zh].map(|name| (name.trim().to_lowercase(), app)))
        .filter(|(name, _)| !name.is_empty())
        .filter(|(name, _)| heard.strip_prefix(name.as_str()).is_some_and(goes_on))
        .max_by_key(|(name, _)| name.len())
        .and_then(|(name, _)| desktop_index::find_by_name(apps, &name))
        .map(|app| app.app_id.clone())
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

/// Run the pre-LLM router.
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

    if tools.get_for(exposure, "yu_open_app").is_some() {
        if let Some(entry) = named_app(prompt) {
            return RouteDecision::OpenApp {
                display_name: preferred_app_display(&entry, prompt),
                app_id: entry.app_id,
            };
        }
    }

    let Some(mut prompt_vecs) = embed_resident_fast(&[prompt.to_string()]).await else {
        return RouteDecision::PassThrough;
    };
    let Some(prompt_vec) = prompt_vecs.pop() else {
        return RouteDecision::PassThrough;
    };

    let mut cache = load_cache();

    // Deferred App MCP tool pre-routing + Skill / App-card pre-routing
    // (both reuse `prompt_vec` — 0 extra embedding calls!)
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

pub(crate) fn format_open_reply(prompt: &str, display_name: &str) -> String {
    let has_cjk = prompt.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
    if has_cjk {
        format!("已打开 {display_name}。")
    } else {
        format!("Opened {display_name}.")
    }
}
