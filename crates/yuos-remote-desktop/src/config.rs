//! Listen address and the administrator commands.

use std::net::SocketAddr;
use std::process::Command;

use anyhow::{anyhow, Context, Result};

pub const PATH: &str = "/etc/yuos/remote-desktop.conf";
const UNIT: &str = "yuos-remote-desktop.service";
const LOCAL: &str = "127.0.0.1:3389";
const PUBLIC: &str = "0.0.0.0:3389";

pub fn listen() -> Result<SocketAddr> {
    let text = match std::fs::read_to_string(PATH) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error).context(PATH),
    };
    for line in text.lines().map(str::trim) {
        if let Some(value) = line.strip_prefix("listen").and_then(|rest| rest.trim_start().strip_prefix('=')) {
            return value.trim().parse().with_context(|| format!("invalid listen address in {PATH}"));
        }
    }
    Ok(LOCAL.parse()?)
}

pub fn status() -> Result<()> {
    let active = Command::new("systemctl").args(["is-active", UNIT]).output()?;
    let state = String::from_utf8_lossy(&active.stdout).trim().to_owned();
    let listen = listen()?;
    println!("Remote desktop: {state}");
    if listen.ip().is_loopback() {
        println!("Listening: {listen} (this computer only)");
        println!("Connect through SSH: ssh -L 13389:{listen} <user>@<this-host>, then point an RDP client at localhost:13389");
    } else {
        println!("Listening: {listen} (reachable from the network)");
    }
    match crate::tls::fingerprint() {
        Some(fingerprint) => println!("Certificate SHA-256: {fingerprint}"),
        None => println!("Certificate SHA-256: created when the service first starts"),
    }
    let user = std::env::var("USER").unwrap_or_default();
    if unsafe { libc::geteuid() } != 0 && !user.is_empty() {
        let output = Command::new("passwd").arg("-S").output()?;
        let usable = String::from_utf8_lossy(&output.stdout).split_whitespace().nth(1) == Some("P");
        if usable {
            println!("Sign in with your account name ({user}) and password.");
        } else {
            println!("Your account ({user}) has no password; remote sign-in needs one: sudo passwd {user}");
        }
    }
    Ok(())
}

pub fn enable(public: bool) -> Result<()> {
    require_root()?;
    let listen = if public { PUBLIC } else { LOCAL };
    std::fs::create_dir_all("/etc/yuos")?;
    std::fs::write(
        PATH,
        format!(
            "# Yu OS remote desktop (RDP). 127.0.0.1 keeps it on this computer;\n\
             # reach it through an SSH tunnel. 0.0.0.0 accepts network connections.\n\
             listen = {listen}\n"
        ),
    )?;
    systemctl(&["enable", UNIT])?;
    systemctl(&["restart", UNIT])?;
    if public {
        println!("Remote desktop accepts network connections on port 3389.");
        println!("Anyone who reaches it can try to sign in; compare the certificate fingerprint in your client.");
    }
    status()
}

pub fn disable() -> Result<()> {
    require_root()?;
    systemctl(&["disable", "--now", UNIT])?;
    println!("Remote desktop is off.");
    Ok(())
}

fn require_root() -> Result<()> {
    if unsafe { libc::geteuid() } != 0 {
        return Err(anyhow!("run with sudo"));
    }
    Ok(())
}

fn systemctl(args: &[&str]) -> Result<()> {
    if !Command::new("systemctl").args(args).status()?.success() {
        return Err(anyhow!("systemctl {} failed", args.join(" ")));
    }
    Ok(())
}
