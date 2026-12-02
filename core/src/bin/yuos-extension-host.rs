//! Unprivileged host for task-scoped App and MCP processes.

fn main() {
    yu::storage::set_private_umask();
    #[cfg(unix)]
    {
        yu::extension_host::host::main();
    }
    #[cfg(not(unix))]
    {
        eprintln!("yuos-extension-host: the extension host requires Unix");
        std::process::exit(1);
    }
}
