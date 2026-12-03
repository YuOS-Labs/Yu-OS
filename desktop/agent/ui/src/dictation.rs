use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

pub(crate) async fn insert(text: String) -> Result<()> {
    tokio::time::timeout(Duration::from_secs(10), async move {
        let mut child = Command::new("/usr/bin/wl-copy")
            .args(["--type", "text/plain;charset=utf-8"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .context("prepare cursor dictation clipboard")?;
        let mut stdin = child.stdin.take().context("open dictation input")?;
        stdin
            .write_all(text.as_bytes())
            .await
            .context("write dictation text")?;
        drop(stdin);
        let status = child.wait().await.context("prepare dictation text")?;
        if !status.success() {
            bail!("Dictation clipboard failed ({status}); see the desktop log");
        }
        let runtime = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .context("XDG_RUNTIME_DIR is required for cursor dictation")?;
        let output = Command::new("/usr/bin/ydotool")
            .args(["key", "29:1", "47:1", "47:0", "29:0"])
            .env("YDOTOOL_SOCKET", runtime.join(".ydotool_socket"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .output()
            .await
            .context("paste cursor dictation")?;
        if !output.status.success() {
            bail!(
                "Cursor dictation failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(())
    })
    .await
    .context("cursor dictation timed out")?
}
