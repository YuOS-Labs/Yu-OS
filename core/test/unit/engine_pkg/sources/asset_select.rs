use super::*;

fn asset(name: &str) -> GhAsset {
    GhAsset {
        name: name.to_string(),
        browser_download_url: format!("https://example.invalid/{name}"),
        size: 1,
        content_type: "application/zip".into(),
        digest: None,
    }
}

fn ctx(os: &str, arch: &str, accel: &str) -> SelectionContext {
    SelectionContext {
        os: os.into(),
        arch: arch.into(),
        accelerator: accel.into(),
    }
}

#[test]
fn llama_cpp_windows_x64_cpu_picks_cpu_zip() {
    let assets = vec![
        asset("cudart-llama-bin-win-cuda-12.4-x64.zip"),
        asset("llama-b9037-bin-win-cpu-x64.zip"),
        asset("llama-b9037-bin-win-cuda-12.4-x64.zip"),
        asset("llama-b9037-bin-win-vulkan-x64.zip"),
        asset("llama-b9037-bin-ubuntu-x64.zip"),
    ];
    let pick = select("llama-cpp", &ctx("windows", "x86_64", "cpu"), &assets).unwrap();
    assert_eq!(pick.name, "llama-b9037-bin-win-cpu-x64.zip");
}

#[test]
fn llama_cpp_windows_x64_cuda_picks_cuda_zip() {
    let assets = vec![
        asset("cudart-llama-bin-win-cuda-12.4-x64.zip"),
        asset("llama-b9037-bin-win-cpu-x64.zip"),
        asset("llama-b9037-bin-win-cuda-12.4-x64.zip"),
    ];
    let pick = select("llama-cpp", &ctx("windows", "x86_64", "cuda"), &assets).unwrap();
    assert_eq!(pick.name, "llama-b9037-bin-win-cuda-12.4-x64.zip");
}

#[test]
fn llama_cpp_excludes_cudart_runtime_packages() {
    let assets = vec![asset("cudart-llama-bin-win-cuda-12.4-x64.zip")];
    let pick = select("llama-cpp", &ctx("windows", "x86_64", "cuda"), &assets);
    assert!(pick.is_none());
}

#[test]
fn llama_cpp_windows_arm64_picks_arm64() {
    let assets = vec![
        asset("llama-b9037-bin-win-cpu-x64.zip"),
        asset("llama-b9037-bin-win-cpu-arm64.zip"),
    ];
    let pick = select("llama-cpp", &ctx("windows", "aarch64", "cpu"), &assets).unwrap();
    assert_eq!(pick.name, "llama-b9037-bin-win-cpu-arm64.zip");
}

#[test]
fn llama_cpp_linux_x64_picks_ubuntu_targz() {
    let assets = vec![
        asset("llama-b9037-bin-win-cpu-x64.zip"),
        asset("llama-b9037-bin-ubuntu-x64.tar.gz"),
        asset("llama-b9037-bin-310p-openEuler-x86.tar.gz"),
    ];
    let pick = select("llama-cpp", &ctx("linux", "x86_64", "cpu"), &assets).unwrap();
    assert_eq!(pick.name, "llama-b9037-bin-ubuntu-x64.tar.gz");
}

#[test]
fn unknown_engine_returns_none() {
    let pick = select("nonsense", &ctx("windows", "x86_64", "cpu"), &[]);
    assert!(pick.is_none());
}

#[test]
fn no_match_returns_none() {
    let assets = vec![asset("llama-b9037-bin-win-cpu-x64.zip")];
    let pick = select("llama-cpp", &ctx("linux", "aarch64", "cpu"), &assets);
    assert!(pick.is_none());
}

#[test]
fn current_context_reads_env_override() {
    std::env::set_var("YUOS_ENGINE_ACCELERATOR", "CUDA");
    let c = SelectionContext::current("llama-cpp");
    assert_eq!(c.accelerator, "cuda");
    std::env::remove_var("YUOS_ENGINE_ACCELERATOR");
}
