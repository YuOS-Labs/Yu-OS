use super::*;

#[test]
fn selects_vulkan_device_and_ignores_cpu_only_engines() {
    assert_eq!(
        available_vulkan_device_from_output(
            "Available devices:\n  Vulkan0: Intel(R) Graphics (LNL)\n"
        ),
        Some("Vulkan0".to_string())
    );
    assert_eq!(
        available_vulkan_device_from_output("Available devices:\n  (none)\n"),
        None
    );
}
