use super::check_package_readiness;

#[test]
fn readiness_accepts_only_finished_rows() {
    let clean = b"example\tinstalled\nother\tconfig-files\nold\tnot-installed\n";
    check_package_readiness(Ok(clean), Ok(false)).unwrap();
    for state in [
        "half-installed",
        "unpacked",
        "half-configured",
        "triggers-awaited",
        "triggers-pending",
        "unexpected",
        "",
        "installed\textra",
    ] {
        let rows = format!("editor\tinstalled\nprivate-fixture\t{state}\n");
        let err = check_package_readiness(Ok(rows.as_bytes()), Ok(false)).unwrap_err();
        assert!(err.starts_with("REPAIR_REQUIRED:") && !err.contains("private-fixture"));
    }
}

#[test]
fn readiness_refuses_incomplete_observations() {
    let clean = b"editor\tinstalled\n";
    let mut reference = None;
    for result in [
        check_package_readiness(Ok(clean), Ok(true)),
        check_package_readiness(Err("private-path".into()), Ok(false)),
        check_package_readiness(Ok(clean), Err("private-path".into())),
        check_package_readiness(Ok(b"editor\tinstalled\nbroken\n"), Ok(false)),
        check_package_readiness(Ok(b"\tinstalled\n"), Ok(false)),
        check_package_readiness(Ok(b"bad\xff\tinstalled\n"), Ok(false)),
        check_package_readiness(Ok(b""), Ok(false)),
        check_package_readiness(Ok(b"editor\tinstalled"), Ok(false)),
    ] {
        let msg = result.unwrap_err();
        assert!(msg.starts_with("REPAIR_REQUIRED:") && !msg.contains("private-path"));
        if let Some(first) = reference.replace(msg.clone()) {
            assert_eq!(first, msg);
        }
    }
}
