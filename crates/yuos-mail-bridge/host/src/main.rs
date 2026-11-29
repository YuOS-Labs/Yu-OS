fn python_arguments(
    mut native_args: impl Iterator<Item = std::ffi::OsString>,
) -> Result<Vec<std::ffi::OsString>, &'static str> {
    let caller = native_args.next();
    if caller.as_deref() != Some(std::ffi::OsStr::new("yu-mail-ai@yuos.io"))
        || native_args.next().is_some()
    {
        return Err("expected only the trusted Thunderbird extension identity");
    }
    Ok(vec![
        std::ffi::OsString::from("-I"),
        std::ffi::OsString::from(format!("{}/native_host.py", yuos_mail_bridge::MAIL_ROOT)),
    ])
}

#[cfg(target_os = "linux")]
fn run_mail_proxy(child: &mut std::process::Child) -> Result<(), String> {
    yuos_mail_bridge::native::run(child, yu::bridge::stdio_cancelled)
}

#[cfg(not(target_os = "linux"))]
fn run_mail_proxy(_child: &mut std::process::Child) -> Result<(), String> {
    Err("Thunderbird Native Messaging bridge requires Linux".to_string())
}

fn main() {
    let args = match python_arguments(std::env::args_os().skip(1)) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("yuos-mail-ai-host: {error}");
            std::process::exit(1);
        }
    };
    if let Err(error) = yu::bridge::run_native_app_host_with_stdio(
        yuos_mail_bridge::MAIL_APP,
        std::path::Path::new(yuos_mail_bridge::MAIL_ROOT),
        std::ffi::OsStr::new("/usr/bin/python3"),
        &args,
        run_mail_proxy,
    ) {
        eprintln!("yuos-mail-ai-host: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/main.rs"
    ));
}
