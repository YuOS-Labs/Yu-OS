//! Host process observation and signaling through the Yu OS broker (`yuosd`).

use serde::{Deserialize, Serialize};

const YU: &str = "/usr/local/bin/yu";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CpuSummary {
    pub user_pct: f32,
    pub system_pct: f32,
    pub idle_pct: f32,
    pub cores: u32,
    pub per_core_pct: Vec<f32>,
    pub load_avg: [f32; 3],
    pub uptime_secs: u64,
    pub total_processes: u32,
    pub total_threads: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MemorySummary {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub app_bytes: u64,
    pub wired_bytes: u64,
    pub compressed_bytes: u64,
    pub cached_bytes: u64,
    pub swap_total_bytes: u64,
    pub swap_used_bytes: u64,
    pub pressure_pct: f32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DiskSummary {
    pub read_bytes_total: u64,
    pub write_bytes_total: u64,
    pub read_ops_total: u64,
    pub write_ops_total: u64,
    pub read_bytes_per_sec: u64,
    pub write_bytes_per_sec: u64,
    pub read_ops_per_sec: u64,
    pub write_ops_per_sec: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NetworkSummary {
    pub rx_bytes_total: u64,
    pub tx_bytes_total: u64,
    pub rx_packets_total: u64,
    pub tx_packets_total: u64,
    pub rx_bytes_per_sec: u64,
    pub tx_bytes_per_sec: u64,
    pub rx_packets_per_sec: u64,
    pub tx_packets_per_sec: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EnergySummary {
    pub battery_pct: Option<f32>,
    pub charging: Option<bool>,
    pub power_watts: Option<f32>,
    pub on_ac: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GpuSummary {
    pub name: Option<String>,
    pub busy_pct: Option<f32>,
    pub vram_used_bytes: Option<u64>,
    pub vram_total_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessEntry {
    pub pid: u32,
    pub ppid: u32,
    pub uid: u32,
    pub user: String,
    pub name: String,
    pub comm: String,
    pub cmdline: String,
    pub state: String,
    pub cpu_pct: f32,
    pub cpu_time_secs: f64,
    pub threads: u32,
    pub rss_bytes: u64,
    pub private_bytes: u64,
    pub shared_bytes: u64,
    pub swap_bytes: u64,
    pub io_read_bytes: u64,
    pub io_write_bytes: u64,
    pub io_read_bps: u64,
    pub io_write_bps: u64,
    pub energy_impact: f32,
    pub fds: u32,
    pub nice: i32,
    pub kind: String,
    pub yuos_app_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_name: Option<String>,
    pub is_gui: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessDetail {
    pub pid: u32,
    pub ppid: u32,
    pub parent_name: String,
    pub user: String,
    pub group: String,
    pub exe: String,
    pub cwd: String,
    pub cmdline: String,
    pub state: String,
    pub nice: i32,
    pub oom_score: i32,
    pub threads: u32,
    pub fds: u32,
    pub virtual_bytes: u64,
    pub rss_bytes: u64,
    pub private_bytes: u64,
    pub shared_bytes: u64,
    pub swap_bytes: u64,
    pub voluntary_ctxt_switches: u64,
    pub nonvoluntary_ctxt_switches: u64,
    pub open_files: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProcessSnapshot {
    pub cpu: CpuSummary,
    pub memory: MemorySummary,
    pub disk: DiskSummary,
    pub network: NetworkSummary,
    pub energy: EnergySummary,
    pub gpu: GpuSummary,
    pub processes: Vec<ProcessEntry>,
    pub detail: Option<ProcessDetail>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    Term,
    Kill,
    Stop,
    Cont,
    Int,
    Hup,
}

impl Signal {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Term => "term",
            Self::Kill => "kill",
            Self::Stop => "stop",
            Self::Cont => "cont",
            Self::Int => "int",
            Self::Hup => "hup",
        }
    }
}

fn kernel_bin() -> String {
    std::env::var("YUOS_KERNEL_BIN")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| YU.to_string())
}

/// Capture a live host process & resource snapshot through `yuosd`.
pub fn snapshot(detail_pid: Option<u32>) -> Result<ProcessSnapshot, crate::BridgeError> {
    let mut args = vec!["__process_snapshot".to_string()];
    if let Some(pid) = detail_pid {
        args.push("--detail".to_string());
        args.push(pid.to_string());
    }
    let bin = kernel_bin();
    let value = crate::yu_call_json_with_binary(&bin, "process", "snapshot", args)?;
    serde_json::from_value(value).map_err(|e| crate::BridgeError::Decode {
        app: "process".into(),
        verb: "snapshot".into(),
        message: e.to_string(),
    })
}

/// Send a signal (`term`, `kill`, `stop`, `cont`, `int`, `hup`) to a host process through `yuosd`.
pub fn signal(pid: u32, sig: Signal) -> Result<(), crate::BridgeError> {
    let bin = kernel_bin();
    let _: serde_json::Value = crate::yu_call_json_with_binary(
        &bin,
        "process",
        "signal",
        [
            "__process_signal".to_string(),
            pid.to_string(),
            sig.as_str().to_string(),
        ],
    )?;
    Ok(())
}
