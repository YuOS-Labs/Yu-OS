use super::{Health, Mark, classify};

#[test]
fn live_state_takes_priority() {
    for old in [Mark::Never, Mark::Retired, Mark::Expected, Mark::Unconfirmed] {
        assert_eq!(classify(&["installed"], old), (Health::Ok, Mark::Expected));
        for state in ["half-installed", "unpacked", "half-configured", "triggers-awaited", "triggers-pending"] {
            assert_eq!(classify(&[state], old), (Health::Damaged, Mark::Expected));
        }
    }
}

#[test]
fn absent_and_residual_config() {
    for states in [&[][..], &["not-installed"][..], &["config-files"][..]] {
        assert_eq!(classify(states, Mark::Expected), (Health::Missing, Mark::Expected));
        assert_eq!(classify(states, Mark::Retired), (Health::Absent, Mark::Retired));
        assert_eq!(classify(states, Mark::Unconfirmed), (Health::Unknown, Mark::Unconfirmed));
    }
    assert_eq!(classify(&["config-files"], Mark::Never), (Health::Unknown, Mark::Unconfirmed));
    assert_eq!(classify(&[], Mark::Never), (Health::Absent, Mark::Never));
    assert_eq!(classify(&["not-installed"], Mark::Never), (Health::Absent, Mark::Never));
}

#[test]
fn multiple_providers() {
    for (a, b, health) in [
        ("config-files", "unpacked", Health::Damaged),
        ("half-installed", "installed", Health::Ok),
        ("not-installed", "installed", Health::Ok),
    ] {
        for states in [[a,b], [b,a]] {
            assert_eq!(classify(&states, Mark::Retired), (health, Mark::Expected));
        }
    }
    assert_eq!(classify(&["not-installed", "config-files"], Mark::Never),
               (Health::Unknown, Mark::Unconfirmed));
}

#[test]
fn fail_closed_and_repeat() {
    for bad in ["", "invalid", "not-installed-extra", " Installed"] {
        assert_eq!(classify(&[bad], Mark::Retired), (Health::Unknown, Mark::Unconfirmed));
        assert_eq!(classify(&[bad, "installed"], Mark::Never), (Health::Ok, Mark::Expected));
        assert_eq!(classify(&["half-installed", bad], Mark::Never), (Health::Damaged, Mark::Expected));
    }
    for old in [Mark::Expected, Mark::Retired, Mark::Unconfirmed] {
        let mut mark = old;
        for _ in 0..10 {
            mark = classify(&["config-files"], mark).1;
            assert_eq!(mark, old);
        }
    }
}
