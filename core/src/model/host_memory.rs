//! Host memory gate for local large language models.
//!
//! Local LLMs need a 64 GB laptop. Firmware and integrated-GPU reservations
//! make such machines report about 62 GiB in `MemTotal`, so the gate accepts
//! 60 GiB. Smaller hosts use cloud LLM providers; embedding, speech and other
//! small local models are not gated here.

const GIB: u64 = 1 << 30;

/// Minimum reported `MemTotal` for running a local LLM.
pub const LOCAL_LLM_MIN_BYTES: u64 = 60 * GIB;

/// `MemTotal` of this host in bytes.
pub fn total_bytes() -> Result<u64, String> {
    let text = std::fs::read_to_string("/proc/meminfo")
        .map_err(|e| format!("cannot read /proc/meminfo: {e}"))?;
    parse_mem_total(&text).ok_or_else(|| "MemTotal missing from /proc/meminfo".into())
}

fn parse_mem_total(meminfo: &str) -> Option<u64> {
    let line = meminfo.lines().find(|l| l.starts_with("MemTotal:"))?;
    let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kib * 1024)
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

