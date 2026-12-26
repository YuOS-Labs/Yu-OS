use super::super::{
    expectations::Profile, manifest::Component, profile::Health, profile_store::Origin,
};
use super::collect;

const ROWS:&[u8]=b"yuos-desktop\t1\tamd64\thalf-installed\thelium-bin\t\t\t\nyuos-base\t1\tamd64\tconfig-files\t\t\t\t\neditor\t2\tamd64\tinstalled\t\t\t\t\n";

#[tokio::test]
async fn source_checks_only_present_packages() {
    let calls = std::cell::Cell::new(0);
    let s = collect(
        || Ok((Profile::default(), Origin::New)),
        || async { Ok(ROWS.to_vec()) },
        |path: std::path::PathBuf| {
            assert_eq!(
                path,
                std::path::Path::new("/usr/lib/yuos/system-components.d/yuos-desktop.json")
            );
            calls.set(calls.get() + 1);
            async { Ok(vec!["yuos-desktop:amd64".to_string()]) }
        },
        || Ok(vec![Component::Core]),
        |name: &str, owners: &[String]| {
            assert_eq!(name, "yuos-desktop");
            assert_eq!(owners, ["yuos-desktop:amd64"]);
            Ok(Some(Component::Desktop))
        },
    )
    .await
    .unwrap();
    assert_eq!(calls.get(), 1);
    assert_eq!(s.health(Component::Desktop), Health::Damaged);
    assert_eq!(s.health(Component::Core), Health::Unknown);
    assert!(s.profile.requires(Component::Desktop, "helium-bin"));
}

#[tokio::test]
async fn source_errors_are_not_empty_observations() {
    for fail in 0..6 {
        let marker = "private-source-text";
        let res = collect(
            || {
                if fail == 0 {
                    Err(marker.to_string())
                } else {
                    Ok((Profile::default(), Origin::New))
                }
            },
            || async {
                match fail {
                    1 => Err(marker.to_string()),
                    2 => Ok(marker.as_bytes().to_vec()),
                    _ => Ok(ROWS.to_vec()),
                }
            },
            |_| async {
                if fail == 3 {
                    Err(marker.to_string())
                } else {
                    Ok(vec!["yuos-desktop".to_string()])
                }
            },
            || {
                if fail == 4 {
                    Err(marker.to_string())
                } else {
                    Ok(vec![])
                }
            },
            |_, _| {
                if fail == 5 {
                    Err(marker.to_string())
                } else {
                    Ok(Some(Component::Desktop))
                }
            },
        )
        .await;
        let err = res.unwrap_err();
        assert!(
            !err.is_empty() && !err.contains(marker),
            "case {fail}: {err}"
        );
    }
}

#[tokio::test]
async fn source_does_not_consult_history_on_restart() {
    let s = collect(
        || Ok((Profile::default(), Origin::Ready)),
        || async { Ok(b"editor\t1\tamd64\tinstalled\t\t\t\t\n".to_vec()) },
        |_| async { panic!("no owner lookup expected") },
        || panic!("no rollback read expected"),
        |_, _| panic!("no manifest expected"),
    )
    .await
    .unwrap();
    assert_eq!(s.health(Component::Desktop), Health::Absent);
}
