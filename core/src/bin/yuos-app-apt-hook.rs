fn main() {
    if let Err(error) = yu::yuosd::app_store::run_apt_hook() {
        eprintln!("yuos-app-apt-hook: {error}");
        std::process::exit(1);
    }
}
