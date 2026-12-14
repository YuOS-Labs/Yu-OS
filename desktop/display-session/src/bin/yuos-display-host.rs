fn main() {
    #[cfg(unix)]
    unsafe {
        libc::umask(0o077);
    }
    #[cfg(target_os = "linux")]
    let result = yuos_display_session::host::run();
    #[cfg(not(target_os = "linux"))]
    let result: Result<(), String> = Err("display activation requires Linux".to_string());
    if let Err(error) = result {
        eprintln!("yuos-display-host: {error}");
        std::process::exit(1);
    }
}
