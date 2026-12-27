use super::{arguments, check_simulation, simulation_arguments, store};
use std::path::Path;

#[test]
fn store_simulation_uses_exact_candidate() {
    for (arch, target) in [("all", "fixture=1:2.0"), ("amd64", "fixture:amd64=1:2.0")] {
        let pkg = store::AptPackage {
            package: "fixture".into(),
            version: "1:2.0".into(),
            architecture: arch.into(),
            size: 42,
            sha256: "a".repeat(64),
            apps: vec![],
        };
        let args = simulation_arguments(&pkg);
        let sep = args.iter().position(|v| v == "--").unwrap();
        assert_eq!(&args[sep + 1..], &[target]);
        for required in [
            "--simulate",
            "--no-remove",
            "--reinstall",
            "--no-install-recommends",
            "install",
            "APT::Get::AllowUnauthenticated=false",
            "Acquire::AllowInsecureRepositories=false",
            "Acquire::AllowDowngradeToInsecureRepositories=false",
            "Acquire::AllowWeakRepositories=false",
            "Acquire::Check-Valid-Until=true",
        ] {
            assert_eq!(args[..sep].iter().filter(|v| *v == required).count(), 1);
        }
        for option in ["Dir::Cache::pkgcache=", "Dir::Cache::srcpkgcache="] {
            assert!(args[..sep].windows(2).any(|p| p == ["-o", option]));
        }
        assert!(!args.iter().any(|v| v.contains("archives=")
            || v.contains("Pre-Install-Pkgs")
            || v.contains("download")
            || v.contains("print-uris")));
        for install in [false, true] {
            let real = arguments(Path::new("/fixture-cache"), &pkg, install);
            assert!(!real.iter().any(|v| v == "--simulate"));
            assert!(real.iter().any(|v| v
                == if install {
                    "--no-download"
                } else {
                    "--download-only"
                }));
            assert_eq!(real.iter().any(|v| v.contains("Pre-Install-Pkgs")), install);
        }
    }
}

#[test]
fn store_simulation_refuses_removals() {
    check_simulation(
        b"Reading package lists...\nInst fixture (1.0 repo [all])\nConf fixture (1.0 repo [all])\n",
    )
    .unwrap();
    for row in [
        "Remv private-name [1.0]",
        "Purg private-name",
        "  Remv\tprivate-name",
        "Remv",
        "Purg",
    ] {
        let input = format!("Inst fixture (1.0 repo [all])\n{row}\n");
        assert!(
            !check_simulation(input.as_bytes())
                .unwrap_err()
                .contains("private-name")
        );
    }
    assert!(check_simulation(b"Inst fixture\xff\n").is_err());
    assert!(check_simulation(b"").is_err());
}
