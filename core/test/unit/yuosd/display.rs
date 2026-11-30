use super::*;

#[test]
fn refuses_last_output_disable_in_validation_inputs() {
    validate_action(
        "disable",
        Some("eDP-1"),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        false,
    )
    .unwrap();
}

#[test]
fn display_kdl_and_monitor_overrides_round_trip() {
    let base = "dofile(\"/etc/xdg/hypr/hyprland.lua\")\nhl.config({input = {kb_layout = \"us\"}})\n";
    let overrides = vec![MonitorOverride {
        output: "eDP-1".to_string(),
        mode: Some((2880, 1920, 120000)),
        position: Some((0, 0)),
        scale: Some(1.5),
        transform: Some("normal".to_string()),
        disabled: Some(false),
        mirror: None,
    }];
    let rendered = render_hypr_config_with_overrides(Some(base), &overrides);
    assert!(rendered.contains("if not _G.__yuos_etc_hyprland_loading then"));
    assert!(rendered.contains("dofile(\"/etc/xdg/hypr/hyprland.lua\")"));
    assert!(rendered.contains("kb_layout = \"us\""));
    assert!(rendered.contains("hl.monitor({ output = \"\", mode = \"2880x1920@120.000\", position = \"auto\", scale = \"1.50\", transform = 0, disabled = false })"));
    assert!(rendered.contains("hl.monitor({ output = \"eDP-1\", mode = \"2880x1920@120.000\", position = \"0x0\", scale = \"1.50\", transform = 0, disabled = false })"));
    let parsed = parse_monitor_overrides(&rendered);
    assert_eq!(parsed, overrides);

    let (outputs, kdl) = build_display_kdl(&[], &parsed);
    assert_eq!(outputs.len(), 1);
    assert_eq!(outputs[0]["scale"], 1.5);
    assert_eq!(outputs[0]["width"], 2880);
    assert_eq!(outputs[0]["height"], 1920);
    assert!(kdl.contains("enabled=#true"));
    assert!(kdl.contains("scale 1.5"));
    assert!(kdl.contains("mode 2880 1920 120000 current=#true preferred=#true"));
}
