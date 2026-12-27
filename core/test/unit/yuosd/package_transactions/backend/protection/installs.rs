use super::match_archives;
use crate::approvals::system_review::DeliveryPackage;
use crate::yuosd::app_store::apt::Package;
use crate::yuosd::package_transactions::backend::Action;

fn pair(name: &str) -> (Action, Package) {
    (
        Action {
            package: name.into(),
            old_version: None,
            old_architecture: None,
            version: Some("2".into()),
            architecture: Some("amd64".into()),
            query: format!("{name}:amd64"),
            purge: false,
        },
        Package {
            file: format!("{name}_2_amd64.deb"),
            identity: DeliveryPackage {
                package: name.into(),
                version: "2".into(),
                architecture: "amd64".into(),
            },
            size: 128,
            sha256: "a".repeat(64),
            inventory: None,
        },
    )
}

#[test]
fn installs_exact_batch() {
    let (mut actions, mut archives): (Vec<_>, Vec<_>) = [
        "yuos-core",
        "yuos-base",
        "yuos-desktop",
        "yuos-desktop-ubuntu",
        "other",
    ]
    .into_iter()
    .map(pair)
    .unzip();
    for (a, old) in actions.iter_mut().zip(["1", "2"]) {
        a.old_version = Some(old.into());
        a.old_architecture = a.architecture.clone();
    }
    archives.reverse();
    let matches = match_archives(&actions, &archives).unwrap();
    assert_eq!(matches.len(), 4);
    for expected in archives.iter().skip(1) {
        assert!(matches.iter().any(|a| std::ptr::eq(*a, expected)));
    }
}

#[test]
fn installs_no_components() {
    let (mut removed, _) = pair("yuos-core");
    removed.version = None;
    removed.architecture = None;
    let (a, p) = pair("ordinary");
    assert!(match_archives(&[removed, a], &[p]).unwrap().is_empty());
    assert!(match_archives(&[], &[]).unwrap().is_empty());
}

#[test]
fn installs_reject_conflict() {
    let (a, p) = pair("yuos-desktop");
    let actions = std::slice::from_ref(&a);
    let archives = std::slice::from_ref(&p);
    assert!(match_archives(&[], archives).is_err());
    assert!(match_archives(actions, &[]).is_err());
    assert!(match_archives(&[a.clone(), a.clone()], archives).is_err());
    assert!(match_archives(actions, &[p.clone(), p.clone()]).is_err());
    let mut missing = a.clone();
    missing.architecture = None;
    assert!(match_archives(&[missing], archives).is_err());
    let mut alias = a.clone();
    alias.package = "yuos-desktop:amd64".into();
    assert!(match_archives(&[alias], &[]).is_err());
    for name in ["", "../archive.deb", "/tmp/pkg.deb", "sub/a.deb", ".", ".."] {
        let mut bad = p.clone();
        bad.file = name.into();
        assert!(match_archives(actions, &[bad]).is_err());
    }
    let (other, mut shared) = pair("ordinary");
    shared.file = p.file.clone();
    assert!(match_archives(&[a.clone(), other], &[p.clone(), shared]).is_err());
    for n in 0..3 {
        let mut bad = p.clone();
        match n {
            0 => bad.identity.package = "yuos-base".into(),
            1 => bad.identity.architecture = "arm64".into(),
            _ => bad.identity.version = "1".into(),
        }
        assert!(match_archives(actions, &[bad]).is_err());
    }
}
