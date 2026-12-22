//! Host memory gate and accounting for local models.
//!
//! Local LLMs need a 64 GB laptop. Firmware and integrated-GPU reservations
//! make such machines report about 62 GiB in `MemTotal`, so the gate accepts
//! 60 GiB. Smaller hosts use cloud LLM providers; embedding, speech and other
//! small local models are not gated here.

use std::collections::HashMap;

pub const MIB: u64 = 1 << 20;
pub const GIB: u64 = 1 << 30;

/// Minimum reported `MemTotal` for running a local LLM.
pub const LOCAL_LLM_MIN_BYTES: u64 = 60 * GIB;

/// `MemTotal` of this host in bytes.
pub fn total_bytes() -> Result<u64, String> {
    read_meminfo_field("MemTotal:")
}

/// `MemAvailable` of this host in bytes.
pub fn available_bytes() -> Result<u64, String> {
    read_meminfo_field("MemAvailable:")
}

fn read_meminfo_field(prefix: &str) -> Result<u64, String> {
    let text = std::fs::read_to_string("/proc/meminfo")
        .map_err(|e| format!("cannot read /proc/meminfo: {e}"))?;
    parse_meminfo_field(&text, prefix)
        .ok_or_else(|| format!("{prefix} missing from /proc/meminfo"))
}

fn parse_meminfo_field(meminfo: &str, prefix: &str) -> Option<u64> {
    let line = meminfo.lines().find(|l| l.starts_with(prefix))?;
    let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kib * 1024)
}

/// Total memory budget reserved for the local model pool based on host RAM.
///
/// Unified-memory laptops share RAM between CPU and integrated GPU, so one
/// pool covers both process and GPU allocations.
pub fn model_budget_bytes() -> u64 {
    let total = total_bytes().unwrap_or(16 * GIB);
    budget_for_total(total)
}

pub fn budget_for_total(total: u64) -> u64 {
    if total >= LOCAL_LLM_MIN_BYTES {
        // Reserve 16 GiB for the OS, desktop shell, and user apps.
        total.saturating_sub(16 * GIB)
    } else {
        // Small-memory hosts only run compact local models (STT/embed/TTS).
        (total / 3).clamp(3 * GIB, 8 * GIB)
    }
}

/// When `MemAvailable` drops below this floor, the broker evicts idle models.
pub fn pressure_floor_bytes(total: u64) -> u64 {
    (total / 8).clamp(1536 * MIB, 6 * GIB)
}

/// Actual memory held by a process: its share of mapped pages (`Pss`) plus
/// unique DRM GPU resident memory (`drm-resident-gtt`, `drm-resident-vram`,
/// `drm-resident-memory`).
///
/// NVIDIA's driver has no `drm-resident-*`; it maps unified GPU memory into the
/// process, where `Pss` counts it once and `VmRSS` twice.
#[cfg(target_os = "linux")]
pub fn process_memory_bytes(pid: u32) -> u64 {
    let mapped = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup"))
        .ok()
        .and_then(|s| parse_meminfo_field(&s, "Pss:"))
        .unwrap_or(0);

    let mut by_client: HashMap<String, u64> = HashMap::new();
    if let Ok(entries) = std::fs::read_dir(format!("/proc/{pid}/fdinfo")) {
        for entry in entries.flatten() {
            let Ok(text) = std::fs::read_to_string(entry.path()) else {
                continue;
            };
            let mut client_id: Option<&str> = None;
            let mut drm_bytes: u64 = 0;
            for line in text.lines() {
                if let Some(rest) = line.strip_prefix("drm-client-id:") {
                    client_id = Some(rest.trim());
                } else if let Some(rest) = line
                    .strip_prefix("drm-resident-gtt:")
                    .or_else(|| line.strip_prefix("drm-resident-vram:"))
                    .or_else(|| line.strip_prefix("drm-resident-memory:"))
                {
                    drm_bytes = drm_bytes.saturating_add(parse_size_with_unit(rest));
                }
            }
            if drm_bytes > 0 {
                let key = client_id.unwrap_or("default").to_string();
                by_client
                    .entry(key)
                    .and_modify(|v| *v = (*v).max(drm_bytes))
                    .or_insert(drm_bytes);
            }
        }
    }

    let gpu: u64 = by_client.values().copied().sum();
    mapped.saturating_add(gpu)
}

#[cfg(not(target_os = "linux"))]
pub fn process_memory_bytes(_pid: u32) -> u64 {
    0
}

#[cfg(target_os = "linux")]
fn parse_size_with_unit(raw: &str) -> u64 {
    let mut parts = raw.split_whitespace();
    let Some(num) = parts.next().and_then(|s| s.parse::<u64>().ok()) else {
        return 0;
    };
    match parts.next() {
        Some("KiB" | "kB" | "KB") => num.saturating_mul(1024),
        Some("MiB" | "MB") => num.saturating_mul(MIB),
        Some("GiB" | "GB") => num.saturating_mul(GIB),
        _ => num,
    }
}

/// Whether `provider` (with optional configured `base_url`) runs the LLM on
/// this host.
pub fn is_local_llm(provider: &str, base_url: Option<&str>) -> bool {
    match provider {
        "llama_local" => true,
        "ollama" => base_url.is_none_or(is_loopback_url),
        _ => false,
    }
}

fn is_loopback_url(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split('/').next().unwrap_or("");
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => authority.split(':').next().unwrap_or(""),
    };
    host.is_empty()
        || host.eq_ignore_ascii_case("localhost")
        || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// `Ok` when this host may run a local LLM, otherwise the user-facing reason.
pub fn local_llm_allowed() -> Result<(), String> {
    check(total_bytes()?)
}

fn check(total: u64) -> Result<(), String> {
    if total >= LOCAL_LLM_MIN_BYTES {
        return Ok(());
    }
    Err(format!(
        "local LLMs need a 64 GB machine; this one has {:.0} GB. Use a cloud provider.",
        total as f64 / GIB as f64
    ))
}

