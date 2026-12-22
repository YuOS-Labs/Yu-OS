//! Host process snapshot and signal broker for Activity Monitor and Agent tools.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::authority::{Authorized, Decision};
use super::client_identity::ClientIdentity;
use super::protocol::BrokerError;
use super::wire::requests::{ProcessSignal, ProcessSnapshot};
use crate::caps::{Cap, Scope, Verb};

#[derive(Debug, Clone, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnergySummary {
    pub battery_pct: Option<f32>,
    pub charging: Option<bool>,
    pub power_watts: Option<f32>,
    pub on_ac: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotResponse {
    pub cpu: CpuSummary,
    pub memory: MemorySummary,
    pub disk: DiskSummary,
    pub network: NetworkSummary,
    pub energy: EnergySummary,
    pub gpu: GpuSummary,
    pub processes: Vec<ProcessEntry>,
    pub detail: Option<ProcessDetail>,
}

type RawCpu = (u64, u64, u64, u64);
type CoreCpu = (u64, u64);

#[derive(Default)]
struct SamplerState {
    last_at: Option<Instant>,
    total_cpu: Option<RawCpu>,
    per_core: Vec<CoreCpu>,
    procs: HashMap<u32, (u64, u64, u64)>,
    disk: Option<RawCpu>,
    net: Option<RawCpu>,
}

fn sampler() -> &'static Mutex<SamplerState> {
    static STATE: OnceLock<Mutex<SamplerState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(SamplerState::default()))
}

pub(crate) fn cli_snapshot(args: &[String]) -> Result<Value, String> {
    let session = std::env::var("YUOS_SESSION")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("host-{}", std::process::id()));
    let detail_pid = match args {
        [] => None,
        [flag, pid] if flag == "--detail" => {
            Some(pid.parse::<u32>().map_err(|_| "invalid detail pid")?)
        }
        _ => return Err("usage: yu __process_snapshot [--detail <pid>]".into()),
    };
    let mut body = json!({ "session": session });
    if let Some(pid) = detail_pid {
        body["detail_pid"] = json!(pid);
    }
    Ok(body)
}

pub(crate) fn cli_signal(args: &[String]) -> Result<Value, String> {
    let session = std::env::var("YUOS_SESSION")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("host-{}", std::process::id()));
    let [pid, signal] = args else {
        return Err("usage: yu __process_signal <pid> <term|kill|stop|cont|int|hup>".into());
    };
    let pid = pid.parse::<u32>().map_err(|_| "invalid pid")?;
    Ok(json!({ "session": session, "pid": pid, "signal": signal }))
}

fn authorize(
    authority: &Decision,
    owner: u32,
    verb: Verb,
) -> Result<Authorized, String> {
    if authority.owner_uid() != owner {
        return Err("process control belongs to another owner".into());
    }
    authority.require(Cap::new(verb, Scope::Wild))
}

pub(crate) async fn snapshot(
    params: Value,
    client: &ClientIdentity,
    authority: &Decision,
) -> Result<Value, BrokerError> {
    let request: ProcessSnapshot = serde_json::from_value(params)
        .map_err(|_| BrokerError::execution("Invalid process snapshot request"))?;
    let owner = client.require_uid().map_err(BrokerError::authorization)?;
    let _authorized = authorize(authority, owner, Verb::PROC_OBSERVE)
        .map_err(BrokerError::authorization)?;

    let detail_pid = request.detail_pid;
    // The whole machine is for official tools such as Activity Monitor. Any
    // other App sees the processes its own sandbox already shows it.
    let app_root = if authority.is_official() {
        None
    } else {
        Some(authority.session().map_err(BrokerError::authorization)?.pid)
    };
    let response = tokio::task::spawn_blocking(move || collect_snapshot(owner, detail_pid, app_root))
        .await
        .map_err(|e| BrokerError::execution(format!("process sampler failed: {e}")))?;
    serde_json::to_value(response).map_err(|e| BrokerError::execution(e.to_string()))
}

pub(crate) async fn signal(
    params: Value,
    client: &ClientIdentity,
    authority: &Decision,
) -> Result<Value, BrokerError> {
    let request: ProcessSignal = serde_json::from_value(params)
        .map_err(|_| BrokerError::execution("Invalid process signal request"))?;
    let owner = client.require_uid().map_err(BrokerError::authorization)?;
    let _authorized = authorize(authority, owner, Verb::PROC_SIGNAL)
        .map_err(BrokerError::authorization)?;

    let pid = request.pid;
    if pid <= 1 || pid == std::process::id() {
        return Err(BrokerError::execution("This process keeps Yu OS running and cannot be stopped"));
    }

    let sig = match request.signal.as_str() {
        "term" => libc::SIGTERM,
        "kill" => libc::SIGKILL,
        "stop" => libc::SIGSTOP,
        "cont" => libc::SIGCONT,
        "int" => libc::SIGINT,
        "hup" => libc::SIGHUP,
        _ => return Err(BrokerError::execution("Unsupported signal")),
    };

    let gone = || BrokerError::execution(format!("Process {pid} no longer exists"));
    let target_uid = read_process_uid(pid).ok_or_else(gone)?;
    if target_uid != owner {
        let started = crate::proc::read_start_time_ticks_pub(pid);
        super::administrator::authorize(owner, super::administrator::Change::Process)
            .await
            .map_err(BrokerError::authorization)?;
        // Another process may have taken this pid while the prompt was open.
        if started.is_none() || crate::proc::read_start_time_ticks_pub(pid) != started {
            return Err(gone());
        }
    }

    let rc = unsafe { libc::kill(pid as libc::pid_t, sig) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        return Err(BrokerError::execution(format!(
            "Failed to send {} to PID {pid}: {err}",
            request.signal.as_str()
        )));
    }

    Ok(json!({
        "ok": true,
        "pid": pid,
        "signal": request.signal.as_str(),
    }))
}

fn collect_snapshot(owner: u32, detail_pid: Option<u32>, app_root: Option<u32>) -> SnapshotResponse {
    let now = Instant::now();
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as u64;
    let clk_tck = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f64;
    let uid_names = load_uid_names();
    let gid_names = load_gid_names();
    let hypr_windows = read_hypr_app_windows(owner);

    let (raw_total_cpu, raw_cores) = read_proc_stat();
    let load_avg = read_loadavg();
    let uptime_secs = read_uptime();
    let memory = read_meminfo();
    let raw_disk = read_diskstats();
    let raw_net = read_netdev();
    let energy = read_energy();
    let gpu = read_gpu();

    let mut state = sampler().lock().unwrap_or_else(|e| e.into_inner());
    let dt = state
        .last_at
        .map(|t| now.duration_since(t).as_secs_f64().max(0.05))
        .unwrap_or(1.0);

    let (user_pct, system_pct, idle_pct) = match state.total_cpu {
        Some((pu, ps, pi, pt)) => {
            let dtot = raw_total_cpu.3.saturating_sub(pt).max(1) as f64;
            let du = raw_total_cpu.0.saturating_sub(pu) as f64;
            let ds = raw_total_cpu.1.saturating_sub(ps) as f64;
            let di = raw_total_cpu.2.saturating_sub(pi) as f64;
            (
                ((du / dtot) * 100.0).clamp(0.0, 100.0) as f32,
                ((ds / dtot) * 100.0).clamp(0.0, 100.0) as f32,
                ((di / dtot) * 100.0).clamp(0.0, 100.0) as f32,
            )
        }
        None => (0.0, 0.0, 100.0),
    };

    let per_core_pct: Vec<f32> = raw_cores
        .iter()
        .enumerate()
        .map(|(i, &(busy, total))| match state.per_core.get(i) {
            Some(&(pb, pt)) => {
                let dtot = total.saturating_sub(pt).max(1) as f64;
                let dbusy = busy.saturating_sub(pb) as f64;
                ((dbusy / dtot) * 100.0).clamp(0.0, 100.0) as f32
            }
            None => 0.0,
        })
        .collect();

    let (read_bps, write_bps, read_ops_s, write_ops_s) = match state.disk {
        Some((pr, pw, pro, pwo)) => (
            (raw_disk.0.saturating_sub(pr) as f64 / dt) as u64,
            (raw_disk.1.saturating_sub(pw) as f64 / dt) as u64,
            (raw_disk.2.saturating_sub(pro) as f64 / dt) as u64,
            (raw_disk.3.saturating_sub(pwo) as f64 / dt) as u64,
        ),
        None => (0, 0, 0, 0),
    };

    let (rx_bps, tx_bps, rx_pps, tx_pps) = match state.net {
        Some((prx, ptx, prp, ptp)) => (
            (raw_net.0.saturating_sub(prx) as f64 / dt) as u64,
            (raw_net.1.saturating_sub(ptx) as f64 / dt) as u64,
            (raw_net.2.saturating_sub(prp) as f64 / dt) as u64,
            (raw_net.3.saturating_sub(ptp) as f64 / dt) as u64,
        ),
        None => (0, 0, 0, 0),
    };

    let mut processes = Vec::with_capacity(256);
    let mut next_procs = HashMap::with_capacity(256);
    let mut proc_scopes: HashMap<u32, String> = HashMap::with_capacity(64);
    let mut total_threads = 0u32;

    if let Ok(entries) = fs::read_dir("/proc") {
        for entry in entries.flatten() {
            let fname = entry.file_name();
            let Some(pid_str) = fname.to_str() else { continue };
            let Ok(pid) = pid_str.parse::<u32>() else { continue };
            if let Some((proc_entry, ticks, io_r, io_w, scope)) =
                read_process_entry(pid, page_size, clk_tck, dt, &uid_names, &state.procs)
            {
                total_threads = total_threads.saturating_add(proc_entry.threads);
                next_procs.insert(pid, (ticks, io_r, io_w));
                if let Some(s) = scope {
                    proc_scopes.insert(pid, s);
                }
                processes.push(proc_entry);
            }
        }
    }

    state.last_at = Some(now);
    state.total_cpu = Some(raw_total_cpu);
    state.per_core = raw_cores;
    state.procs = next_procs;
    state.disk = Some(raw_disk);
    state.net = Some(raw_net);
    drop(state);

    apply_window_app_groups(&mut processes, &proc_scopes, &hypr_windows);

    let cores = per_core_pct.len().max(1) as u32;
    let total_processes = processes.len() as u32;
    if let Some(root) = app_root {
        keep_process_tree(&mut processes, root);
    }
    let detail = detail_pid
        .and_then(|pid| read_process_detail(pid, owner, &uid_names, &gid_names, &processes));

    SnapshotResponse {
        cpu: CpuSummary {
            user_pct,
            system_pct,
            idle_pct,
            cores,
            per_core_pct,
            load_avg,
            uptime_secs,
            total_processes,
            total_threads,
        },
        memory,
        disk: DiskSummary {
            read_bytes_total: raw_disk.0,
            write_bytes_total: raw_disk.1,
            read_ops_total: raw_disk.2,
            write_ops_total: raw_disk.3,
            read_bytes_per_sec: read_bps,
            write_bytes_per_sec: write_bps,
            read_ops_per_sec: read_ops_s,
            write_ops_per_sec: write_ops_s,
        },
        network: NetworkSummary {
            rx_bytes_total: raw_net.0,
            tx_bytes_total: raw_net.1,
            rx_packets_total: raw_net.2,
            tx_packets_total: raw_net.3,
            rx_bytes_per_sec: rx_bps,
            tx_bytes_per_sec: tx_bps,
            rx_packets_per_sec: rx_pps,
            tx_packets_per_sec: tx_pps,
        },
        energy,
        gpu,
        processes,
        detail,
    }
}

fn read_process_uid(pid: u32) -> Option<u32> {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("Uid:") {
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}

fn read_process_entry(
    pid: u32,
    page_size: u64,
    clk_tck: f64,
    dt: f64,
    uid_names: &HashMap<u32, String>,
    prev_procs: &HashMap<u32, (u64, u64, u64)>,
) -> Option<(ProcessEntry, u64, u64, u64, Option<String>)> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    let comm = stat[open + 1..close].to_string();
    let fields: Vec<&str> = stat[close + 2..].split_whitespace().collect();
    if fields.len() < 22 {
        return None;
    }

    let state = fields[0].to_string();
    let ppid: u32 = fields[1].parse().unwrap_or(0);
    let utime: u64 = fields[11].parse().unwrap_or(0);
    let stime: u64 = fields[12].parse().unwrap_or(0);
    let nice: i32 = fields[16].parse().unwrap_or(0);
    let threads: u32 = fields[17].parse().unwrap_or(1);
    let rss_pages: u64 = fields[21].parse().unwrap_or(0);
    let rss_bytes = rss_pages.saturating_mul(page_size);
    let ticks = utime.saturating_add(stime);
    let cpu_time_secs = ticks as f64 / clk_tck;

    let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    let mut uid = 0u32;
    let mut rss_anon = 0u64;
    let mut rss_file = 0u64;
    let mut rss_shmem = 0u64;
    let mut swap_bytes = 0u64;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("Uid:") {
            uid = rest.split_whitespace().next().and_then(|v| v.parse().ok()).unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("RssAnon:") {
            rss_anon = parse_kb(rest);
        } else if let Some(rest) = line.strip_prefix("RssFile:") {
            rss_file = parse_kb(rest);
        } else if let Some(rest) = line.strip_prefix("RssShmem:") {
            rss_shmem = parse_kb(rest);
        } else if let Some(rest) = line.strip_prefix("VmSwap:") {
            swap_bytes = parse_kb(rest);
        }
    }
    let private_bytes = if rss_anon > 0 { rss_anon } else { rss_bytes };
    let shared_bytes = rss_file.saturating_add(rss_shmem);

    let (io_read_bytes, io_write_bytes) = read_proc_io(pid);

    let (cpu_pct, io_read_bps, io_write_bps) = match prev_procs.get(&pid) {
        Some(&(pticks, pr, pw)) => {
            let d_ticks = ticks.saturating_sub(pticks) as f64;
            let pct = ((d_ticks / clk_tck) / dt * 100.0).max(0.0) as f32;
            let rb = (io_read_bytes.saturating_sub(pr) as f64 / dt) as u64;
            let wb = (io_write_bytes.saturating_sub(pw) as f64 / dt) as u64;
            (pct, rb, wb)
        }
        None => (0.0, 0, 0),
    };

    let cmdline = read_cmdline(pid);
    let cgroup = fs::read_to_string(format!("/proc/{pid}/cgroup")).unwrap_or_default();
    let fds = fs::read_dir(format!("/proc/{pid}/fd"))
        .map(|d| d.count() as u32)
        .unwrap_or(0);

    let yuos_app_id = detect_yuos_app(&cmdline);
    let name = friendly_name(&comm, &cmdline, yuos_app_id.as_deref());
    let scope = extract_app_scope(&cgroup);
    let is_gui = cmdline.contains("--gui")
        && !comm.contains("applet")
        && comm != "yuos-desktop-sh"
        && comm != "yuos-agent-ui";

    let kind = if yuos_app_id.is_some()
        || comm.starts_with("yuos")
        || comm == "yu"
        || comm == "quickshell"
        || comm == "Hyprland"
    {
        "YuOS".to_string()
    } else if uid == 0 || ppid == 2 || cgroup.contains("system.slice") {
        "System".to_string()
    } else if is_gui {
        "App".to_string()
    } else {
        "User".to_string()
    };

    let io_mb_s = (io_read_bps.saturating_add(io_write_bps)) as f32 / (1024.0 * 1024.0);
    let energy_impact = (cpu_pct * 0.8 + io_mb_s * 2.5).max(0.0);
    let user = uid_names
        .get(&uid)
        .cloned()
        .unwrap_or_else(|| uid.to_string());

    Some((
        ProcessEntry {
            pid,
            ppid,
            uid,
            user,
            name,
            comm,
            cmdline,
            state,
            cpu_pct,
            cpu_time_secs,
            threads,
            rss_bytes,
            private_bytes,
            shared_bytes,
            swap_bytes,
            io_read_bytes,
            io_write_bytes,
            io_read_bps,
            io_write_bps,
            energy_impact,
            fds,
            nice,
            kind,
            yuos_app_id,
            app_name: None,
            is_gui,
        },
        ticks,
        io_read_bytes,
        io_write_bytes,
        scope,
    ))
}

fn extract_app_scope(cgroup: &str) -> Option<String> {
    for line in cgroup.lines() {
        if let Some((_, path)) = line.rsplit_once("::") {
            if let Some(pos) = path.find("/app.slice/") {
                let unit = path[pos + "/app.slice/".len()..].split('/').next()?;
                if unit.ends_with(".scope") {
                    return Some(unit.to_string());
                }
            }
        }
    }
    None
}

fn desktop_app_names() -> &'static HashMap<String, String> {
    static NAMES: OnceLock<HashMap<String, String>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let mut map = HashMap::new();
        for dir in ["/usr/share/applications", "/usr/local/share/applications"] {
            let Ok(entries) = fs::read_dir(dir) else { continue };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) != Some("desktop") {
                    continue;
                }
                let Ok(text) = fs::read_to_string(&path) else { continue };
                let mut in_entry = false;
                let mut name = None;
                let mut wm_class = None;
                for line in text.lines() {
                    let line = line.trim();
                    if line.starts_with('[') {
                        in_entry = line == "[Desktop Entry]";
                        continue;
                    }
                    if !in_entry {
                        continue;
                    }
                    if let Some(v) = line.strip_prefix("Name=") {
                        name = Some(v.trim().to_string());
                    } else if let Some(v) = line.strip_prefix("StartupWMClass=") {
                        wm_class = Some(v.trim().to_ascii_lowercase());
                    }
                }
                if let Some(name) = name {
                    if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                        map.entry(stem.to_ascii_lowercase()).or_insert_with(|| name.clone());
                    }
                    if let Some(cls) = wm_class {
                        map.insert(cls, name);
                    }
                }
            }
        }
        map
    })
}

fn read_hypr_app_windows(owner: u32) -> HashMap<u32, String> {
    let mut out = HashMap::new();
    let hypr_dir = format!("/run/user/{owner}/hypr");
    let Ok(entries) = fs::read_dir(&hypr_dir) else {
        return out;
    };
    let Some(sock_path) = entries
        .flatten()
        .map(|e| e.path().join(".socket.sock"))
        .find(|p| p.exists())
    else {
        return out;
    };
    let Ok(mut stream) = UnixStream::connect(&sock_path) else {
        return out;
    };
    let timeout = Some(Duration::from_millis(200));
    let _ = stream.set_read_timeout(timeout);
    let _ = stream.set_write_timeout(timeout);
    if stream.write_all(b"j/clients").is_err() {
        return out;
    }
    let mut buf = String::new();
    if stream.read_to_string(&mut buf).is_err() {
        return out;
    }
    let Ok(clients) = serde_json::from_str::<Vec<Value>>(&buf) else {
        return out;
    };
    let names = desktop_app_names();
    for client in clients {
        let Some(pid) = client.get("pid").and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok()) else {
            continue;
        };
        if pid <= 1 {
            continue;
        }
        let class = client.get("class").and_then(Value::as_str).unwrap_or("").trim();
        let title = client.get("title").and_then(Value::as_str).unwrap_or("").trim();
        let lower = class.to_ascii_lowercase();
        let app_name = names
            .get(&lower)
            .cloned()
            .or_else(|| (!title.is_empty() && lower == "github").then(|| "GitHub Copilot".into()))
            .or_else(|| (!class.is_empty()).then(|| class.to_string()))
            .or_else(|| (!title.is_empty()).then(|| title.to_string()))
            .unwrap_or_else(|| format!("PID {pid}"));
        out.entry(pid).or_insert(app_name);
    }
    out
}

fn apply_window_app_groups(
    processes: &mut [ProcessEntry],
    proc_scopes: &HashMap<u32, String>,
    hypr_windows: &HashMap<u32, String>,
) {
    if hypr_windows.is_empty() {
        return;
    }
    let ppid_map: HashMap<u32, u32> = processes.iter().map(|p| (p.pid, p.ppid)).collect();
    let mut scope_apps: HashMap<&str, &str> = HashMap::new();
    for (win_pid, app_name) in hypr_windows {
        if let Some(scope) = proc_scopes.get(win_pid) {
            scope_apps.entry(scope.as_str()).or_insert(app_name.as_str());
        }
    }

    for p in processes.iter_mut() {
        let mut found = hypr_windows.get(&p.pid).map(String::as_str);
        if found.is_none() {
            let mut cur = p.ppid;
            for _ in 0..16 {
                if cur <= 1 {
                    break;
                }
                if let Some(name) = hypr_windows.get(&cur) {
                    found = Some(name.as_str());
                    break;
                }
                match ppid_map.get(&cur) {
                    Some(&next) if next != cur => cur = next,
                    _ => break,
                }
            }
        }
        if found.is_none() {
            if let Some(scope) = proc_scopes.get(&p.pid) {
                found = scope_apps.get(scope.as_str()).copied();
            }
        }

        if let Some(app_name) = found {
            p.is_gui = true;
            p.app_name = Some(app_name.to_string());
        } else {
            p.is_gui = false;
            p.app_name = None;
        }
    }
}

/// Keep `root` and the processes it started. Every process descends from 0 and
/// 1, so a session that has no process of its own yet keeps nothing.
fn keep_process_tree(processes: &mut Vec<ProcessEntry>, root: u32) {
    let parents: HashMap<u32, u32> = processes.iter().map(|p| (p.pid, p.ppid)).collect();
    processes.retain(|process| {
        root > 1
            && std::iter::successors(Some(process.pid), |pid| parents.get(pid).copied())
                .take(parents.len())
                .any(|pid| pid == root)
    });
}

fn read_process_detail(
    pid: u32,
    owner: u32,
    uid_names: &HashMap<u32, String>,
    gid_names: &HashMap<u32, String>,
    processes: &[ProcessEntry],
) -> Option<ProcessDetail> {
    let entry = processes.iter().find(|p| p.pid == pid)?;
    let parent_name = processes
        .iter()
        .find(|p| p.pid == entry.ppid)
        .map(|p| p.name.clone())
        .unwrap_or_else(|| if entry.ppid == 0 { "kernel".into() } else { entry.ppid.to_string() });

    // The kernel shows a standard account these paths only for its own processes.
    let private = entry.uid != owner && super::server::desktop_accounts::restricted(owner);
    let link = |name: &str| {
        (!private)
            .then(|| fs::read_link(format!("/proc/{pid}/{name}")).ok())
            .flatten()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let (exe, cwd) = (link("exe"), link("cwd"));
    let oom_score = fs::read_to_string(format!("/proc/{pid}/oom_score"))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);

    let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    let mut gid = 0u32;
    let mut virtual_bytes = 0u64;
    let mut voluntary = 0u64;
    let mut nonvoluntary = 0u64;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("Gid:") {
            gid = rest.split_whitespace().next().and_then(|v| v.parse().ok()).unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("VmSize:") {
            virtual_bytes = parse_kb(rest);
        } else if let Some(rest) = line.strip_prefix("voluntary_ctxt_switches:") {
            voluntary = rest.trim().parse().unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("nonvoluntary_ctxt_switches:") {
            nonvoluntary = rest.trim().parse().unwrap_or(0);
        }
    }

    let mut open_files = Vec::new();
    if let (false, Ok(dir)) = (private, fs::read_dir(format!("/proc/{pid}/fd"))) {
        for fd in dir.flatten().take(128) {
            if let Ok(target) = fs::read_link(fd.path()) {
                open_files.push(target.to_string_lossy().into_owned());
            }
        }
    }
    open_files.sort();
    open_files.dedup();

    Some(ProcessDetail {
        pid,
        ppid: entry.ppid,
        parent_name,
        user: uid_names.get(&entry.uid).cloned().unwrap_or_else(|| entry.user.clone()),
        group: gid_names.get(&gid).cloned().unwrap_or_else(|| gid.to_string()),
        exe,
        cwd,
        cmdline: entry.cmdline.clone(),
        state: entry.state.clone(),
        nice: entry.nice,
        oom_score,
        threads: entry.threads,
        fds: entry.fds,
        virtual_bytes,
        rss_bytes: entry.rss_bytes,
        private_bytes: entry.private_bytes,
        shared_bytes: entry.shared_bytes,
        swap_bytes: entry.swap_bytes,
        voluntary_ctxt_switches: voluntary,
        nonvoluntary_ctxt_switches: nonvoluntary,
        open_files,
    })
}

fn read_proc_stat() -> (RawCpu, Vec<CoreCpu>) {
    let text = fs::read_to_string("/proc/stat").unwrap_or_default();
    let mut total = (0u64, 0u64, 0u64, 0u64);
    let mut cores = Vec::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(label) = parts.next() else { continue };
        if !label.starts_with("cpu") {
            continue;
        }
        let nums: Vec<u64> = parts.filter_map(|p| p.parse().ok()).collect();
        if nums.len() < 4 {
            continue;
        }
        let user = nums[0].saturating_add(nums[1]);
        let system = nums[2]
            .saturating_add(*nums.get(5).unwrap_or(&0))
            .saturating_add(*nums.get(6).unwrap_or(&0));
        let idle = nums[3].saturating_add(*nums.get(4).unwrap_or(&0));
        let sum: u64 = nums.iter().copied().sum();
        if label == "cpu" {
            total = (user, system, idle, sum);
        } else if label[3..].chars().all(|c| c.is_ascii_digit()) {
            cores.push((sum.saturating_sub(idle), sum));
        }
    }
    (total, cores)
}

fn read_loadavg() -> [f32; 3] {
    let text = fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let mut parts = text.split_whitespace();
    [
        parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0),
        parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0),
        parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0),
    ]
}

fn read_uptime() -> u64 {
    fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
        .map(|v| v as u64)
        .unwrap_or(0)
}

fn read_meminfo() -> MemorySummary {
    let text = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let mut map: HashMap<&str, u64> = HashMap::new();
    for line in text.lines() {
        if let Some((k, rest)) = line.split_once(':') {
            map.insert(k.trim(), parse_kb(rest));
        }
    }
    let total = *map.get("MemTotal").unwrap_or(&0);
    let avail = *map.get("MemAvailable").unwrap_or(&0);
    let buffers = *map.get("Buffers").unwrap_or(&0);
    let cached = *map.get("Cached").unwrap_or(&0);
    let sreclaimable = *map.get("SReclaimable").unwrap_or(&0);
    let sunreclaim = *map.get("SUnreclaim").unwrap_or(&0);
    let pagetables = *map.get("PageTables").unwrap_or(&0);
    let kstack = *map.get("KernelStack").unwrap_or(&0);
    let swap_total = *map.get("SwapTotal").unwrap_or(&0);
    let swap_free = *map.get("SwapFree").unwrap_or(&0);
    let compressed = map
        .get("Zswap")
        .copied()
        .filter(|&v| v > 0)
        .unwrap_or_else(|| *map.get("Zswapped").unwrap_or(&0));

    let used = total.saturating_sub(avail);
    let wired = sunreclaim.saturating_add(pagetables).saturating_add(kstack);
    let cached_total = buffers.saturating_add(cached).saturating_add(sreclaimable);
    let app = used.saturating_sub(wired).saturating_sub(compressed);
    let swap_used = swap_total.saturating_sub(swap_free);

    let pressure_pct = if total > 0 {
        let mem_ratio = (used as f64 / total as f64) * 100.0;
        let swap_bump = (swap_used as f64 / total as f64) * 35.0;
        (mem_ratio + swap_bump).clamp(0.0, 100.0) as f32
    } else {
        0.0
    };

    MemorySummary {
        total_bytes: total,
        used_bytes: used,
        app_bytes: app,
        wired_bytes: wired,
        compressed_bytes: compressed,
        cached_bytes: cached_total,
        swap_total_bytes: swap_total,
        swap_used_bytes: swap_used,
        pressure_pct,
    }
}

fn is_whole_disk(name: &str) -> bool {
    if name.starts_with("loop") || name.starts_with("ram") || name.starts_with("dm-") || name.starts_with("zram") {
        return false;
    }
    if name.starts_with("nvme") || name.starts_with("mmcblk") {
        return !name.contains('p')
            || name
                .rsplit_once('p')
                .is_none_or(|(_, suffix)| !suffix.chars().all(|c| c.is_ascii_digit()));
    }
    if name.starts_with("sd") || name.starts_with("vd") || name.starts_with("hd") {
        return !name.chars().next_back().is_some_and(|c| c.is_ascii_digit());
    }
    false
}

fn read_diskstats() -> (u64, u64, u64, u64) {
    let text = fs::read_to_string("/proc/diskstats").unwrap_or_default();
    let (mut rb, mut wb, mut ro, mut wo) = (0u64, 0u64, 0u64, 0u64);
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 10 || !is_whole_disk(f[2]) {
            continue;
        }
        ro = ro.saturating_add(f[3].parse::<u64>().unwrap_or(0));
        rb = rb.saturating_add(f[5].parse::<u64>().unwrap_or(0).saturating_mul(512));
        wo = wo.saturating_add(f[7].parse::<u64>().unwrap_or(0));
        wb = wb.saturating_add(f[9].parse::<u64>().unwrap_or(0).saturating_mul(512));
    }
    (rb, wb, ro, wo)
}

fn read_netdev() -> (u64, u64, u64, u64) {
    let text = fs::read_to_string("/proc/net/dev").unwrap_or_default();
    let (mut rx_b, mut tx_b, mut rx_p, mut tx_p) = (0u64, 0u64, 0u64, 0u64);
    for line in text.lines().skip(2) {
        let Some((iface, rest)) = line.split_once(':') else { continue };
        if iface.trim() == "lo" {
            continue;
        }
        let f: Vec<&str> = rest.split_whitespace().collect();
        if f.len() < 10 {
            continue;
        }
        rx_b = rx_b.saturating_add(f[0].parse::<u64>().unwrap_or(0));
        rx_p = rx_p.saturating_add(f[1].parse::<u64>().unwrap_or(0));
        tx_b = tx_b.saturating_add(f[8].parse::<u64>().unwrap_or(0));
        tx_p = tx_p.saturating_add(f[9].parse::<u64>().unwrap_or(0));
    }
    (rx_b, tx_b, rx_p, tx_p)
}

fn read_energy() -> EnergySummary {
    let mut battery_pct = None;
    let mut charging = None;
    let mut power_watts = None;
    let mut on_ac = None;

    if let Ok(entries) = fs::read_dir("/sys/class/power_supply") {
        for entry in entries.flatten() {
            let p = entry.path();
            let kind = fs::read_to_string(p.join("type")).unwrap_or_default();
            match kind.trim() {
                "Battery" if battery_pct.is_none() => {
                    battery_pct = fs::read_to_string(p.join("capacity"))
                        .ok()
                        .and_then(|s| s.trim().parse::<f32>().ok());
                    charging = fs::read_to_string(p.join("status"))
                        .ok()
                        .map(|s| matches!(s.trim(), "Charging" | "Full"));
                    if let Ok(uw) = fs::read_to_string(p.join("power_now"))
                        .and_then(|s| s.trim().parse::<f64>().map_err(std::io::Error::other))
                    {
                        power_watts = Some((uw / 1_000_000.0) as f32);
                    } else if let (Ok(ua), Ok(uv)) = (
                        fs::read_to_string(p.join("current_now"))
                            .and_then(|s| s.trim().parse::<f64>().map_err(std::io::Error::other)),
                        fs::read_to_string(p.join("voltage_now"))
                            .and_then(|s| s.trim().parse::<f64>().map_err(std::io::Error::other)),
                    ) {
                        power_watts = Some(((ua * uv) / 1e12) as f32);
                    }
                }
                "Mains" | "USB" => {
                    if fs::read_to_string(p.join("online"))
                        .ok()
                        .is_some_and(|s| s.trim() == "1")
                    {
                        on_ac = Some(true);
                    } else if on_ac.is_none() {
                        on_ac = Some(false);
                    }
                }
                _ => {}
            }
        }
    }

    EnergySummary {
        battery_pct,
        charging,
        power_watts,
        on_ac,
    }
}

fn read_gpu() -> GpuSummary {
    if let Ok(entries) = fs::read_dir("/sys/class/drm") {
        for entry in entries.flatten() {
            let fname = entry.file_name();
            let Some(s) = fname.to_str() else { continue };
            if !s.starts_with("card") || s.contains('-') {
                continue;
            }
            let dev = entry.path().join("device");
            let busy_pct = fs::read_to_string(dev.join("gpu_busy_percent"))
                .ok()
                .and_then(|v| v.trim().parse::<f32>().ok());
            let vram_used = fs::read_to_string(dev.join("mem_info_vram_used"))
                .ok()
                .and_then(|v| v.trim().parse::<u64>().ok());
            let vram_total = fs::read_to_string(dev.join("mem_info_vram_total"))
                .ok()
                .and_then(|v| v.trim().parse::<u64>().ok());
            if busy_pct.is_some() || vram_total.is_some() {
                let name = fs::read_to_string(dev.join("product_name"))
                    .ok()
                    .map(|v| v.trim().to_string())
                    .filter(|v| !v.is_empty());
                return GpuSummary {
                    name,
                    busy_pct,
                    vram_used_bytes: vram_used,
                    vram_total_bytes: vram_total,
                };
            }
        }
    }
    GpuSummary {
        name: None,
        busy_pct: None,
        vram_used_bytes: None,
        vram_total_bytes: None,
    }
}

fn read_proc_io(pid: u32) -> (u64, u64) {
    let Ok(text) = fs::read_to_string(format!("/proc/{pid}/io")) else {
        return (0, 0);
    };
    let (mut r, mut w) = (0u64, 0u64);
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("read_bytes:") {
            r = rest.trim().parse().unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("write_bytes:") {
            w = rest.trim().parse().unwrap_or(0);
        }
    }
    (r, w)
}

fn read_cmdline(pid: u32) -> String {
    let Ok(bytes) = fs::read(format!("/proc/{pid}/cmdline")) else {
        return String::new();
    };
    if bytes.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = bytes
        .split(|&b| b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect();
    let joined = parts.join(" ");
    if joined.len() > 512 {
        joined.chars().take(512).collect()
    } else {
        joined
    }
}

fn detect_yuos_app(cmdline: &str) -> Option<String> {
    if let Some(pos) = cmdline.find("/usr/lib/yuos/apps/") {
        let rest = &cmdline[pos + "/usr/lib/yuos/apps/".len()..];
        let id = rest.split(['/', ' ']).next()?;
        if !id.is_empty() {
            return Some(id.to_string());
        }
    }
    None
}

fn friendly_name(comm: &str, cmdline: &str, yuos_app_id: Option<&str>) -> String {
    if let Some(app_id) = yuos_app_id {
        return app_id.to_string();
    }
    if matches!(comm, "python3" | "python" | "node" | "sh" | "bash") {
        let mut parts = cmdline.split_whitespace();
        let _ = parts.next();
        if let Some(arg) = parts.find(|a| !a.starts_with('-')) {
            if let Some(base) = Path::new(arg).file_name().and_then(|s| s.to_str()) {
                return format!("{comm} ({base})");
            }
        }
    }
    comm.to_string()
}

fn parse_kb(rest: &str) -> u64 {
    rest.split_whitespace()
        .next()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0)
        .saturating_mul(1024)
}

fn load_uid_names() -> HashMap<u32, String> {
    let mut map = HashMap::new();
    if let Ok(text) = fs::read_to_string("/etc/passwd") {
        for line in text.lines() {
            let f: Vec<&str> = line.split(':').collect();
            if f.len() >= 3 {
                if let Ok(uid) = f[2].parse::<u32>() {
                    map.insert(uid, f[0].to_string());
                }
            }
        }
    }
    map
}

fn load_gid_names() -> HashMap<u32, String> {
    let mut map = HashMap::new();
    if let Ok(text) = fs::read_to_string("/etc/group") {
        for line in text.lines() {
            let f: Vec<&str> = line.split(':').collect();
            if f.len() >= 3 {
                if let Ok(gid) = f[2].parse::<u32>() {
                    map.insert(gid, f[0].to_string());
                }
            }
        }
    }
    map
}
