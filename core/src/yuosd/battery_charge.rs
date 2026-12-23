//! Hardware battery charge limit control for standard Linux `power_supply`
//! thresholds and Microsoft Surface SSAM Smart Charging.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChargeMode {
    Full,
    Adaptive,
    Limit80,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub supported: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<ChargeMode>,
    pub available_modes: Vec<ChargeMode>,
}

impl Status {
    fn unsupported() -> Self {
        Self {
            supported: false,
            mode: None,
            available_modes: Vec::new(),
        }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::fs::{self, File, OpenOptions};
    use std::io::{ErrorKind, Read};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::time::Duration;

    use serde::{Deserialize, Serialize};

    use super::{ChargeMode, Status};
    use crate::i18n::{current_locale, tr, Locale, LocalizedStr};

    const STATE_MAX_BYTES: u64 = 256;
    const SSAM_CDEV_PATH: &str = "/dev/surface/aggregator";
    const SSAM_DEVICES_DIR: &str = "/sys/bus/surface_aggregator/devices";
    const SYSFS_POWER_DIR: &str = "/sys/class/power_supply";
    const SSAM_CDEV_REQUEST: libc::c_ulong = 0xC028_A501;
    const SSAM_FLAG_HAS_RESPONSE: u16 = 0x0001;
    const FULL_TIMEOUT_SECS: u32 = 7 * 24 * 3600;
    const RENEW_BELOW_SECS: u32 = 3 * 24 * 3600;
    const LIMIT_UNSUPPORTED: LocalizedStr =
        LocalizedStr::new("Battery charge limit is not supported on this device")
            .zh("此设备不支持电池充电上限");

    #[derive(Serialize, Deserialize)]
    struct SavedPolicy {
        mode: ChargeMode,
    }

    #[repr(C, packed)]
    struct SsamCdevPayload {
        data: u64,
        length: u16,
        pad: [u8; 6],
    }

    #[repr(C, packed)]
    struct SsamCdevRequest {
        target_category: u8,
        target_id: u8,
        command_id: u8,
        instance_id: u8,
        flags: u16,
        status: i16,
        payload: SsamCdevPayload,
        response: SsamCdevPayload,
    }

    #[derive(Clone, Copy)]
    struct SsamChargeState {
        modes_mask: u32,
        current_mode: u8,
        setting: u32,
    }

    fn policy_path() -> PathBuf {
        crate::paths::data_dir().join("power/charge-mode.json")
    }

    fn load_saved_mode() -> Option<ChargeMode> {
        let path = policy_path();
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&path)
            .ok()?;
        if !file.metadata().ok()?.is_file() {
            return None;
        }
        let mut raw = String::new();
        file.take(STATE_MAX_BYTES + 1).read_to_string(&mut raw).ok()?;
        if raw.len() as u64 > STATE_MAX_BYTES {
            return None;
        }
        serde_json::from_str::<SavedPolicy>(raw.trim())
            .ok()
            .map(|p| p.mode)
    }

    fn save_mode(mode: ChargeMode) -> Result<(), String> {
        let bytes = serde_json::to_vec(&SavedPolicy { mode }).map_err(|e| e.to_string())?;
        crate::agent::util::atomic_write_with_fsync(&policy_path(), &bytes)
            .map_err(|e| {
                tr(
                    format!("Could not save battery charge mode: {e}"),
                    format!("无法存储电池充电模式：{e}"),
                )
            })
    }

    // --- Surface SSAM backend ---

    fn find_ssam_battery() -> Option<(u8, u8)> {
        let entries = fs::read_dir(SSAM_DEVICES_DIR).ok()?;
        let mut candidates = Vec::new();
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let parts: Vec<&str> = name.split(':').collect();
            if parts.len() != 5 {
                continue;
            }
            let Ok(domain) = u8::from_str_radix(parts[0], 16) else { continue };
            let Ok(category) = u8::from_str_radix(parts[1], 16) else { continue };
            let Ok(target) = u8::from_str_radix(parts[2], 16) else { continue };
            let Ok(instance) = u8::from_str_radix(parts[3], 16) else { continue };
            let Ok(function) = u8::from_str_radix(parts[4], 16) else { continue };
            if domain == 0x01 && category == 0x02 && function == 0x00 {
                candidates.push((target, instance));
            }
        }
        candidates.sort_unstable();
        candidates.into_iter().next()
    }

    fn open_ssam() -> Result<File, String> {
        if !Path::new(SSAM_CDEV_PATH).exists() {
            let _ = Command::new("/usr/sbin/modprobe")
                .arg("surface_aggregator_cdev")
                .env_clear()
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            for _ in 0..10 {
                if Path::new(SSAM_CDEV_PATH).exists() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(40));
            }
        }
        OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
            .open(SSAM_CDEV_PATH)
            .map_err(|e| format!("open {SSAM_CDEV_PATH}: {e}"))
    }

    fn ssam_request(
        file: &File,
        tc: u8,
        tid: u8,
        cid: u8,
        iid: u8,
        has_response: bool,
        payload: &[u8],
    ) -> Result<Vec<u8>, String> {
        let mut resp_buf = [0u8; 64];
        let mut req = SsamCdevRequest {
            target_category: tc,
            target_id: tid,
            command_id: cid,
            instance_id: iid,
            flags: if has_response { SSAM_FLAG_HAS_RESPONSE } else { 0 },
            status: 0,
            payload: SsamCdevPayload {
                data: if payload.is_empty() {
                    0
                } else {
                    payload.as_ptr() as u64
                },
                length: payload.len() as u16,
                pad: [0; 6],
            },
            response: SsamCdevPayload {
                data: if has_response {
                    resp_buf.as_mut_ptr() as u64
                } else {
                    0
                },
                length: if has_response {
                    resp_buf.len() as u16
                } else {
                    0
                },
                pad: [0; 6],
            },
        };
        let rc = unsafe { libc::ioctl(file.as_raw_fd(), SSAM_CDEV_REQUEST as _, &mut req) };
        if rc < 0 {
            return Err(format!(
                "SSAM ioctl ({tc:#04x}:{cid:#04x}): {}",
                std::io::Error::last_os_error()
            ));
        }
        let status = req.status;
        if status != 0 {
            return Err(format!("SSAM request ({tc:#04x}:{cid:#04x}) returned status {status}"));
        }
        let len = (req.response.length as usize).min(resp_buf.len());
        Ok(resp_buf[..len].to_vec())
    }

    fn ssam_get_charge_state(file: &File, tid: u8, iid: u8) -> Option<SsamChargeState> {
        let resp = ssam_request(file, 0x02, tid, 0x09, iid, true, &[])
            .or_else(|_| {
                if iid != 0 {
                    ssam_request(file, 0x02, tid, 0x09, 0x00, true, &[])
                } else {
                    Err(String::new())
                }
            })
            .ok()?;
        if resp.len() < 10 {
            return None;
        }
        let modes_mask = u32::from_le_bytes([resp[0], resp[1], resp[2], resp[3]]);
        if modes_mask == 0 {
            return None;
        }
        Some(SsamChargeState {
            modes_mask,
            current_mode: resp[4],
            setting: u32::from_le_bytes([resp[6], resp[7], resp[8], resp[9]]),
        })
    }

    fn ssam_set_charge_mode(
        file: &File,
        tid: u8,
        iid: u8,
        mode: u8,
        setting: u32,
    ) -> Result<(), String> {
        let s = setting.to_le_bytes();
        let payload = [mode, s[0], s[1], s[2], s[3]];
        ssam_request(file, 0x02, tid, 0x0a, iid, false, &payload).map(|_| ())
    }

    fn ssam_bcl_supported(file: &File) -> bool {
        ssam_request(file, 0x01, 0x01, 0x3a, 0x00, true, &[])
            .ok()
            .and_then(|r| r.first().copied())
            .is_some_and(|b| (b & 0x10) != 0)
    }

    fn ssam_bcl_active(file: &File) -> bool {
        ssam_request(file, 0x01, 0x01, 0x41, 0x00, true, &[])
            .ok()
            .filter(|r| r.len() >= 2)
            .is_some_and(|r| (u16::from_le_bytes([r[0], r[1]]) & 0x0440) != 0)
    }

    fn ssam_bcl_disengage(file: &File) -> Result<(), String> {
        ssam_request(file, 0x01, 0x01, 0x43, 0x00, true, &[]).map(|_| ())
    }

    fn ssam_wait_mode(
        file: &File,
        tid: u8,
        iid: u8,
        mode: u8,
        locale: Locale,
    ) -> Result<(), String> {
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(100));
            if ssam_get_charge_state(file, tid, iid).is_some_and(|s| s.current_mode == mode) {
                return Ok(());
            }
        }
        Err(locale
            .pick(
                "The battery firmware did not apply the charge mode",
                "电池固件没有应用此充电模式",
            )
            .into())
    }

    // Without a firmware Unlimited mode, 100% is Adaptive plus a Smart Charging
    // hold that yuosd keeps releasing, so the saved policy is the mode.
    fn ssam_status(file: &File, tid: u8, iid: u8, saved: Option<ChargeMode>) -> Option<Status> {
        if let Some(state) = ssam_get_charge_state(file, tid, iid) {
            let mut available_modes = vec![ChargeMode::Full];
            if (state.modes_mask & 1) != 0 {
                available_modes.push(ChargeMode::Adaptive);
            }
            if (state.modes_mask & 2) != 0 {
                available_modes.push(ChargeMode::Limit80);
            }
            let mode = match state.current_mode {
                1 => ChargeMode::Limit80,
                2 => ChargeMode::Full,
                _ if (state.modes_mask & 4) == 0 && saved == Some(ChargeMode::Full) => {
                    ChargeMode::Full
                }
                _ if available_modes.contains(&ChargeMode::Adaptive) => ChargeMode::Adaptive,
                _ => ChargeMode::Full,
            };
            return Some(Status {
                supported: true,
                mode: Some(mode),
                available_modes,
            });
        }
        if ssam_bcl_supported(file) {
            let mode = if saved == Some(ChargeMode::Full) {
                ChargeMode::Full
            } else {
                ChargeMode::Adaptive
            };
            return Some(Status {
                supported: true,
                mode: Some(mode),
                available_modes: vec![ChargeMode::Full, ChargeMode::Adaptive],
            });
        }
        None
    }

    /// `locale` is for the error: a person reads it in Settings, otherwise it is logged.
    fn ssam_apply(
        file: &File,
        tid: u8,
        iid: u8,
        desired: ChargeMode,
        locale: Locale,
    ) -> Result<(), String> {
        if let Some(state) = ssam_get_charge_state(file, tid, iid) {
            match desired {
                ChargeMode::Adaptive => {
                    if (state.modes_mask & 1) == 0 {
                        return Err(locale
                            .pick(
                                "Adaptive charging is not supported on this device",
                                "此设备不支持自适应充电",
                            )
                            .into());
                    }
                    ssam_set_charge_mode(file, tid, iid, 0, 0)?;
                    ssam_wait_mode(file, tid, iid, 0, locale)?;
                }
                ChargeMode::Limit80 => {
                    if (state.modes_mask & 2) == 0 {
                        return Err(locale
                            .pick(
                                "80% charge limit is not supported on this device",
                                "此设备不支持 80% 充电上限",
                            )
                            .into());
                    }
                    ssam_set_charge_mode(file, tid, iid, 1, 80)?;
                    ssam_wait_mode(file, tid, iid, 1, locale)?;
                }
                ChargeMode::Full => {
                    if (state.modes_mask & 4) != 0 {
                        ssam_set_charge_mode(file, tid, iid, 2, FULL_TIMEOUT_SECS)?;
                        ssam_wait_mode(file, tid, iid, 2, locale)?;
                        let _ = ssam_bcl_disengage(file);
                    } else {
                        if state.current_mode == 1 && (state.modes_mask & 1) != 0 {
                            ssam_set_charge_mode(file, tid, iid, 0, 0)?;
                            ssam_wait_mode(file, tid, iid, 0, locale)?;
                        }
                        ssam_bcl_disengage(file)?;
                    }
                }
            }
            return Ok(());
        }
        if ssam_bcl_supported(file) {
            return match desired {
                ChargeMode::Full => ssam_bcl_disengage(file),
                ChargeMode::Adaptive => Ok(()),
                ChargeMode::Limit80 => Err(locale
                    .pick(
                        "Fixed 80% limit is not supported on this device",
                        "此设备不支持固定的 80% 上限",
                    )
                    .into()),
            };
        }
        Err(locale
            .pick("Surface battery charge control is unavailable", "Surface 电池充电控制不可用")
            .into())
    }

    // --- Standard Linux power_supply sysfs backend ---

    fn sysfs_batteries() -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(SYSFS_POWER_DIR) else {
            return Vec::new();
        };
        let mut dirs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|dir| {
                fs::read_to_string(dir.join("type")).is_ok_and(|t| t.trim() == "Battery")
                    && dir.join("charge_control_end_threshold").is_file()
            })
            .collect();
        dirs.sort();
        dirs
    }

    fn read_sysfs_u8(path: &Path) -> Option<u8> {
        fs::read_to_string(path).ok()?.trim().parse().ok()
    }

    fn sysfs_status(dirs: &[PathBuf]) -> Option<Status> {
        let first = dirs.first()?;
        let end = read_sysfs_u8(&first.join("charge_control_end_threshold"))?;
        let mode = if end <= 85 {
            ChargeMode::Limit80
        } else {
            ChargeMode::Full
        };
        Some(Status {
            supported: true,
            mode: Some(mode),
            available_modes: vec![ChargeMode::Full, ChargeMode::Limit80],
        })
    }

    fn sysfs_apply(dirs: &[PathBuf], desired: ChargeMode, locale: Locale) -> Result<(), String> {
        if dirs.is_empty() {
            return Err(LIMIT_UNSUPPORTED.get(locale).into());
        }
        match desired {
            ChargeMode::Adaptive => {
                return Err(locale
                    .pick(
                        "Adaptive charging is not supported on this device",
                        "此设备不支持自适应充电",
                    )
                    .into());
            }
            ChargeMode::Limit80 => {
                for dir in dirs {
                    let start_path = dir.join("charge_control_start_threshold");
                    if read_sysfs_u8(&start_path).is_some_and(|s| s >= 80) {
                        let _ = fs::write(&start_path, "75\n");
                    }
                    fs::write(dir.join("charge_control_end_threshold"), "80\n")
                        .map_err(|e| {
                            locale.pick(
                                format!("Failed to set 80% charge threshold: {e}"),
                                format!("无法设置 80% 充电上限：{e}"),
                            )
                        })?;
                }
            }
            ChargeMode::Full => {
                for dir in dirs {
                    fs::write(dir.join("charge_control_end_threshold"), "100\n")
                        .map_err(|e| {
                            locale.pick(
                                format!("Failed to set 100% charge threshold: {e}"),
                                format!("无法设置 100% 充电上限：{e}"),
                            )
                        })?;
                    let start_path = dir.join("charge_control_start_threshold");
                    if start_path.is_file()
                        && fs::write(&start_path, "0\n")
                            .is_err_and(|e| e.kind() == ErrorKind::InvalidInput)
                    {
                        let _ = fs::write(&start_path, "95\n");
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn settings(set_mode: Option<ChargeMode>) -> Result<Status, String> {
        let mut saved = load_saved_mode();

        if let Some((tid, iid)) = find_ssam_battery() {
            if let Ok(file) = open_ssam() {
                if let Some(desired) = set_mode {
                    ssam_apply(&file, tid, iid, desired, current_locale())?;
                    save_mode(desired)?;
                    saved = Some(desired);
                }
                if let Some(status) = ssam_status(&file, tid, iid, saved) {
                    return Ok(status);
                }
            }
        }

        let dirs = sysfs_batteries();
        if !dirs.is_empty() {
            if let Some(desired) = set_mode {
                sysfs_apply(&dirs, desired, current_locale())?;
                save_mode(desired)?;
            }
            if let Some(status) = sysfs_status(&dirs) {
                return Ok(status);
            }
        }

        if set_mode.is_some() {
            return Err(LIMIT_UNSUPPORTED.current().into());
        }
        Ok(Status::unsupported())
    }

    pub(super) fn maintain_saved_policy() {
        let Some(desired) = load_saved_mode() else {
            return;
        };

        if let Some((tid, iid)) = find_ssam_battery() {
            if let Ok(file) = open_ssam() {
                if let Some(state) = ssam_get_charge_state(&file, tid, iid) {
                    let needs_apply = match desired {
                        ChargeMode::Adaptive => state.current_mode != 0,
                        ChargeMode::Limit80 => state.current_mode != 1,
                        ChargeMode::Full => {
                            if (state.modes_mask & 4) != 0 {
                                state.current_mode != 2 || state.setting < RENEW_BELOW_SECS
                            } else {
                                state.current_mode == 1 || ssam_bcl_active(&file)
                            }
                        }
                    };
                    if needs_apply {
                        if let Err(error) = ssam_apply(&file, tid, iid, desired, Locale::En) {
                            tracing::warn!(%error, ?desired, "failed to maintain Surface battery charge mode");
                        }
                    }
                    return;
                } else if ssam_bcl_supported(&file) {
                    if desired == ChargeMode::Full && ssam_bcl_active(&file) {
                        let _ = ssam_bcl_disengage(&file);
                    }
                    return;
                }
            }
        }

        let dirs = sysfs_batteries();
        if let Some(current) = sysfs_status(&dirs) {
            if current.mode != Some(desired) {
                if let Err(error) = sysfs_apply(&dirs, desired, Locale::En) {
                    tracing::warn!(%error, ?desired, "failed to maintain sysfs battery charge mode");
                }
            }
        }
    }
}

pub fn settings(set_mode: Option<ChargeMode>) -> Result<Status, String> {
    #[cfg(target_os = "linux")]
    {
        imp::settings(set_mode)
    }
    #[cfg(not(target_os = "linux"))]
    {
        if set_mode.is_some() {
            Err("Battery charge limit is not supported on this platform".into())
        } else {
            Ok(Status::unsupported())
        }
    }
}

#[cfg(target_os = "linux")]
pub fn spawn_maintenance() {
    tokio::spawn(async {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(30 * 60));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            let _ = tokio::task::spawn_blocking(imp::maintain_saved_policy).await;
        }
    });
}
