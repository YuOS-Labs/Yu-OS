use super::{Operation, arguments, simulation_arguments};

#[test]
fn simulation_preserves_closed_operations() {
    use Operation::*;
    let id = "0123456789abcdef0123456789abcdef";
    let package = || "fixture-notes".to_string();
    let packages = || vec![package(), "fixture-editor".into()];
    let version = || "1:2.3-1".to_string();
    let restore = |previous_version| Restore {
        package: package(),
        previous_version,
        was_held: false,
        mutation_session: "fixture".into(),
        mutation_seq: 1,
    };
    for op in [
        Install { package: package() },
        Remove { package: package() },
        Purge { package: package() },
        Upgrade { package: package() },
        InstallPackages {
            packages: packages(),
        },
        RemovePackages {
            packages: packages(),
        },
        PurgePackages {
            packages: packages(),
        },
        UpgradePackages {
            packages: packages(),
        },
        UpgradeAll,
        InstallVersion {
            package: package(),
            version: version(),
        },
        InstallRelease {
            package: package(),
            version: version(),
        },
        restore(None),
        restore(Some(version())),
    ] {
        let normal = arguments(&op, id, false).unwrap();
        let simulated = simulation_arguments(&op, id).unwrap();
        assert_eq!(simulated.iter().filter(|v| *v == "--simulate").count(), 1);
        assert!(
            simulated.iter().position(|v| v == "--simulate").unwrap()
                < simulated.iter().position(|v| v == "--").unwrap()
        );
        for option in ["Dir::Cache::pkgcache=", "Dir::Cache::srcpkgcache="] {
            assert!(simulated.windows(2).any(|p| p == ["-o", option]));
        }
        assert!(!simulated.iter().any(|v| v.contains(id)
            || v.contains("archives=")
            || v.contains("Pre-Install-Pkgs")
            || v.contains("download")));
        assert!(
            normal
                .iter()
                .any(|v| v.starts_with("Dir::Cache::archives=") && v.contains(id))
        );
        let strip = |args: &[String]| {
            let mut out = Vec::new();
            let mut it = args.iter();
            while let Some(v) = it.next() {
                if v == "-o" {
                    let opt = it.next().unwrap();
                    if !opt.starts_with("Dir::Cache::") {
                        out.push(v.clone());
                        out.push(opt.clone());
                    }
                } else if v != "--simulate" {
                    out.push(v.clone());
                }
            }
            out
        };
        assert_eq!(strip(&simulated), strip(&normal));
        let applied = arguments(&op, id, true).unwrap();
        assert!(applied.iter().any(|v| v.contains("Pre-Install-Pkgs")));
        assert!(!applied.iter().any(|v| v == "--simulate"));
    }
    assert!(simulation_arguments(&UpgradeAll, "../bad").is_err());
    assert!(
        simulation_arguments(
            &EnsurePackages {
                packages: packages()
            },
            id
        )
        .is_err()
    );
}
