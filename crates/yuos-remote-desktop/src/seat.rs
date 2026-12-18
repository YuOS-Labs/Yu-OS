//! One virtual KMS device per remote session. The packaged udev rule assigns
//! `yuos-rdp-*` devices to their own logind seat, so the remote login is an
//! ordinary seat session for libseat and the compositor's DRM backend, and is
//! never shown on a physical console.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};

const CONFIGFS: &str = "/sys/kernel/config/vkms";
const PREFIX: &str = "yuos-rdp-";

pub fn load_driver() -> Result<()> {
    if !Path::new(CONFIGFS).is_dir() {
        let status = std::process::Command::new("/usr/sbin/modprobe")
            .args(["vkms", "create_default_dev=0"])
            .status()
            .context("run modprobe vkms")?;
        if !status.success() || !Path::new(CONFIGFS).is_dir() {
            return Err(anyhow!("the vkms kernel driver with configfs support is unavailable"));
        }
    }
    for entry in std::fs::read_dir(CONFIGFS)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if name.starts_with(PREFIX) {
            destroy(&Path::new(CONFIGFS).join(&name));
        }
    }
    Ok(())
}

pub struct RemoteSeat {
    root: PathBuf,
    name: String,
}

impl RemoteSeat {
    pub fn create(uid: u32) -> Result<Self> {
        let name = format!("{PREFIX}{uid}");
        let root = Path::new(CONFIGFS).join(&name);
        destroy(&root);
        let seat = Self { root, name };
        seat.build().with_context(|| format!("create virtual display {}", seat.name))?;
        seat.wait_for_logind()?;
        Ok(seat)
    }

    pub fn seat(&self) -> String {
        format!("seat-{}", self.name)
    }

    fn build(&self) -> Result<()> {
        let root = &self.root;
        // A cursor plane keeps pointer motion off the composited frames; the
        // RDP client draws the pointer itself.
        for dir in ["planes/primary", "planes/cursor", "crtcs/crtc", "encoders/encoder", "connectors/connector"] {
            std::fs::create_dir_all(root.join(dir))?;
        }
        std::fs::write(root.join("planes/primary/type"), "1")?;
        std::fs::write(root.join("planes/cursor/type"), "2")?;
        std::fs::write(root.join("connectors/connector/status"), "1")?;
        for plane in ["primary", "cursor"] {
            std::os::unix::fs::symlink(root.join("crtcs/crtc"), root.join(format!("planes/{plane}/possible_crtcs/crtc")))?;
        }
        std::os::unix::fs::symlink(root.join("crtcs/crtc"), root.join("encoders/encoder/possible_crtcs/crtc"))?;
        std::os::unix::fs::symlink(
            root.join("encoders/encoder"),
            root.join("connectors/connector/possible_encoders/encoder"),
        )?;
        std::fs::write(root.join("enabled"), "1")?;
        Ok(())
    }

    fn wait_for_logind(&self) -> Result<()> {
        let seat = Path::new("/run/systemd/seats").join(self.seat());
        let deadline = Instant::now() + Duration::from_secs(10);
        while !seat.exists() {
            if Instant::now() > deadline {
                return Err(anyhow!("logind did not create {}", self.seat()));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }
}

impl Drop for RemoteSeat {
    fn drop(&mut self) {
        destroy(&self.root);
    }
}

fn destroy(root: &Path) {
    if !root.exists() {
        return;
    }
    let _ = std::fs::write(root.join("enabled"), "0");
    let entries = |dir: PathBuf| -> Vec<PathBuf> {
        std::fs::read_dir(dir).map(|entries| entries.flatten().map(|entry| entry.path()).collect()).unwrap_or_default()
    };
    for group in ["planes", "encoders", "connectors"] {
        for item in entries(root.join(group)) {
            for links in ["possible_crtcs", "possible_encoders"] {
                for link in entries(item.join(links)) {
                    let _ = std::fs::remove_file(link);
                }
            }
        }
    }
    for group in ["planes", "crtcs", "encoders", "connectors"] {
        for item in entries(root.join(group)) {
            let _ = std::fs::remove_dir(item);
        }
    }
    if let Err(error) = std::fs::remove_dir(root) {
        tracing::warn!(path = %root.display(), %error, "could not remove virtual display");
    }
}
