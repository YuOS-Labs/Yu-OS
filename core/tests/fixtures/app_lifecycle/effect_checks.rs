use super::app_lifecycle::{Effect, Fault, Part, Service, effects::Change};
#[test]
fn changes_record_only_dispatched_effects() {
    for (kind, label, part, effect) in [
        (Change::Repair, "repair", Part::Dpkg, Effect::Dispatch),
        (Change::Download, "download", Part::Apt, Effect::Dispatch),
        (Change::Stage, "stage", Part::Apt, Effect::Write),
        (Change::Overlay, "overlay", Part::Snapshot, Effect::Write),
    ] {
        let mut s = Service::default();
        let m = s.mark_effects();
        s.fault(Fault::Before(label));
        assert!(s.change(kind, "abc").is_err());
        assert!(s.unchanged_since(&m));
        s.fault(Fault::After(label));
        assert!(s.change(kind, "abc").is_err());
        assert_eq!(s.count(part, effect), 1);
        assert_eq!(s.calls()[0].detail, format!("{label} abc"));
        assert!(!s.unchanged_since(&m));
        let m = s.mark_effects();
        s.change(kind, "abc").unwrap();
        assert!(!s.restart().unchanged_since(&m));
    }
}

#[test]
fn stale_marks_and_unlogged_changes_are_detected() {
    let mut s = Service::default();
    s.change(Change::Repair, "abc").unwrap();
    let m = s.mark_effects();
    let mut other = Service::default();
    assert!(!other.unchanged_since(&m));
    other.change(Change::Repair, "xyz").unwrap();
    assert!(!other.unchanged_since(&m));
    s.install("abc", Some("1"));
    assert!(!s.unchanged_since(&m));
}

#[test]
fn queries_preserve_marks_but_dispatch_and_retirement_do_not() {
    let mut s = Service::default();
    s.install("abc", Some("1"));
    s.dispatch("install", &["abc"]).unwrap();
    let m = s.mark_effects();
    s.script("abc", &["Remv abc [1]"]);
    let _ = s.simulate("abc").unwrap();
    assert!(s.unchanged_since(&m));
    s.dispatch("install", &["abc"]).unwrap();
    assert!(!s.unchanged_since(&m));
    let m = s.mark_effects();
    s.retire("abc").unwrap();
    assert!(!s.unchanged_since(&m));
}
