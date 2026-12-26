//! Self-checks of the offline package-service double. They show what the double
//! records and replays; no production protection is exercised.

#[path = "fixtures/app_lifecycle/mod.rs"]
mod app_lifecycle;
#[path = "fixtures/app_lifecycle/effect_checks.rs"]
mod effect_checks;

use std::collections::BTreeMap;

use app_lifecycle::{Action, Channel, Clock, Context, Effect, Failure, Fault, Part, Scope, Service};

/// `expectedProtected` is deliberately not read: the double decides nothing.
#[derive(serde::Deserialize)]
struct Baseline {
    versions: BTreeMap<String, String>,
    cases: Vec<Case>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Case {
    id: String,
    target: String,
    installed: Vec<String>,
    remove: Vec<String>,
    apt_lines: Vec<String>,
}

const REF: &str = "app/example/Doc";
const INVOCATION: &str = "0123456789abcdef0123456789abcdef";

fn baseline() -> Baseline {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/app_lifecycle/p0_baseline.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn case<'a>(baseline: &'a Baseline, id: &str) -> &'a Case {
    baseline.cases.iter().find(|case| case.id == id).unwrap()
}

/// A case's installed set; versions only where the baseline reports them.
fn machine(baseline: &Baseline, id: &str) -> Service {
    let mut service = Service::default();
    for name in &case(baseline, id).installed {
        service.install(name, baseline.versions.get(name).map(String::as_str));
    }
    service
}

fn names(plan: &[Action]) -> Vec<&str> {
    plan.iter().map(|action| action.package.as_str()).collect()
}

#[test]
fn baseline_replay() {
    let baseline = baseline();
    assert_eq!(baseline.cases.len(), 4);
    let mut plans = BTreeMap::new();
    for case in &baseline.cases {
        let mut service = machine(&baseline, &case.id);
        service.script(&case.target, &case.apt_lines);
        let plan = service.simulate(&case.target).unwrap();
        // The reported lines replay into the reported removals, in order.
        assert_eq!(names(&plan), case.remove, "{}", case.id);
        for action in &plan {
            // A bracketed version comes from memory; an unreported one stays unknown.
            let bracket = case.apt_lines.iter().any(|line| line.contains(&format!(" {} [", action.package)));
            assert_eq!(action.old_version, bracket.then(|| baseline.versions[&action.package].clone()),
                "{} {}", case.id, action.package);
        }
        // Replaying a plan is a pure read.
        assert!(service.calls().iter().all(|call| call.effect == Effect::Query), "{}", case.id);
        plans.insert(case.id.clone(), plan);
    }
    // Versions come from memory: the reported ones resolve, the others stay unknown.
    let mut service = machine(&baseline, "desktop-indirect");
    assert_eq!(service.status("yuos-desktop").unwrap().version.as_deref(), Some("1:0.1.0+r20261225.02"));
    assert_eq!(service.status("yuos-app-browser").unwrap().version, None);
    assert_eq!(service.status("fixture-editor"), None);
    service.script("unreported", &["Remv yuos-app-browser [9.9]"]);
    assert_eq!(service.simulate("unreported").unwrap()[0].old_version, None);
    // One target, two installed sets: the plans differ, so the name alone decides nothing.
    let indirect = &plans["desktop-indirect"];
    assert_eq!(names(&indirect[1..]), ["yuos-app-browser", "yuos-apps-agent", "yuos-desktop"]);
    assert_eq!(plans["headless"], indirect[..1]);
}

#[test]
fn mixed_plan_replay() {
    #[derive(serde::Deserialize)]
    struct Plans {
        cases: Vec<PlanCase>,
    }

    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct PlanCase {
        id: String,
        installed: BTreeMap<String, String>,
        apt_lines: Vec<String>,
        removed: Vec<String>,
    }

    let input = include_str!("fixtures/app_lifecycle/plan_cases.json");
    let plans: Plans = serde_json::from_str(input).unwrap();
    assert_eq!(plans.cases.len(), 6);
    for case in plans.cases {
        let mut service = Service::default();
        for (name, version) in &case.installed {
            service.install(name, Some(version));
        }
        let before = service.state();
        service.script(&case.id, &case.apt_lines);
        let actions = service.simulate(&case.id).unwrap();
        let removed: Vec<_> = actions.iter().filter(|a| a.version.is_none())
            .map(|a| a.package.as_str()).collect();
        assert_eq!(removed, case.removed, "{}", case.id);
        for action in &actions {
            assert_eq!(action.old_version.as_ref(), case.installed.get(&action.package));
            assert_eq!(action.purge, case.id == "direct");
        }
        assert_eq!(service.state(), before);
        assert!(service.calls().iter().all(|call| call.effect == Effect::Query));
    }
}

#[test]
fn plan_drift() {
    let baseline = baseline();
    let key = "remove helium-bin";
    let mut service = machine(&baseline, "desktop-indirect");
    service.script(key, &case(&baseline, "headless").apt_lines);
    service.script(key, &case(&baseline, "desktop-indirect").apt_lines);
    let first = service.simulate(key).unwrap();
    let second = service.simulate(key).unwrap();
    // Same target: the second solve keeps the first removal and appends the desktop's.
    assert_eq!(second[..1], first);
    assert_eq!(names(&second[1..]), ["yuos-app-browser", "yuos-apps-agent", "yuos-desktop"]);
    // A further solve without a script fails explicitly; it is never an empty plan.
    assert_eq!(service.simulate(key),
        Err(Failure::Refused("no scripted solver output for remove helium-bin".into())));
    assert_eq!(service.calls().len(), 2);
    // A bracket memory no longer confirms is drift, not a plan.
    service.script(key, &case(&baseline, "headless").apt_lines);
    service.install("helium-bin", Some("0.24.0.1-1"));
    assert_eq!(service.simulate(key), Err(Failure::Refused(
        "The installed package changed during concrete planning: helium-bin".into())));
}

#[test]
fn effect_counters() {
    let mut service = Service::default();
    service.install("fixture-editor", Some("1.0"));
    service.script("install fixture-editor", &["Inst fixture-editor [1.0] (2.0 fixture [amd64])"]);
    let before = service.state();
    // Planning is read-only: every call is a query and nothing durable moves.
    let plan = service.simulate("install fixture-editor").unwrap();
    service.flatpak_commit(Scope::User, REF).unwrap();
    assert_eq!(service.calls().len(), 2);
    assert!(service.calls().iter().all(|call| call.effect == Effect::Query));
    assert_eq!(service.state(), before);
    service.retire("yuos-app-browser").unwrap();
    service.dispatch("install", &["fixture-editor=2.0"]).unwrap();
    service.dpkg_apply(&plan[0]).unwrap();
    service.save_receipt("yuos-app-browser", "yuos-app-browser", "2.0", "digest").unwrap();
    service.flatpak_deploy(Scope::User, REF, "commit").unwrap();
    // Stop, dispatch and write are counted per service: [query, stop, dispatch, write].
    assert_eq!([Part::Apt, Part::Dpkg, Part::Flatpak, Part::Snapshot, Part::Controller].map(|part| [
        service.count(part, Effect::Query), service.count(part, Effect::Stop),
        service.count(part, Effect::Dispatch), service.count(part, Effect::Write)]),
        [[1, 0, 1, 0], [0, 0, 0, 1], [1, 0, 1, 1], [0, 0, 0, 1], [0, 1, 0, 0]]);
    // Arguments and order are part of the record: query, query, stop, dispatch, write, ...
    assert_eq!(service.calls().iter().map(|call| call.detail.as_str()).collect::<Vec<_>>(), [
        "simulate install fixture-editor: Inst fixture-editor [1.0] (2.0 fixture [amd64])",
        "commit User app/example/Doc", "retire yuos-app-browser", "apt-get install -- fixture-editor=2.0",
        "install fixture-editor 2.0", "receipt yuos-app-browser #1", "deploy User app/example/Doc",
        "commit User app/example/Doc commit"]);
    let after = service.state();
    assert_eq!(after.installed["fixture-editor"].version.as_deref(), Some("2.0"));
    assert!(after.stopped.contains("yuos-app-browser"));
    assert_eq!((after.receipts.len(), after.flatpaks.len()), (1, 1));
}

#[test]
fn interruption() {
    // Before any write: the plan was read and the App stopped, no package touched.
    let mut service = Service::default();
    service.install("fixture-editor", Some("1.0"));
    service.script("remove fixture-editor", &["Remv fixture-editor [1.0]"]);
    service.simulate("remove fixture-editor").unwrap();
    service.fault(Fault::Before("dispatch"));
    service.retire("yuos-app-browser").unwrap();
    assert_eq!(service.dispatch("remove", &["fixture-editor"]), Err(Failure::Interrupted(Fault::Before("dispatch"))));
    assert!(service.calls().iter().all(|call| call.effect != Effect::Write));
    let (logged, durable) = (service.calls().len(), service.state());
    service = service.restart();
    assert_eq!((service.calls().len(), service.state()), (logged, durable));
    // Partial write: a package with two receipts loses only the first; a restart finishes nothing.
    service.save_receipt("fixture-app-a", "fixture-apps", "1.0", "a").unwrap();
    service.save_receipt("fixture-app-b", "fixture-apps", "1.0", "b").unwrap();
    service.fault(Fault::After("receipt-remove"));
    assert_eq!(service.remove_package("fixture-apps"), Err(Failure::Interrupted(Fault::After("receipt-remove"))));
    let partial = service.state();
    assert_eq!(partial.receipts.keys().collect::<Vec<_>>(), ["fixture-app-b"]);
    assert_eq!(service.count(Part::Snapshot, Effect::Write), 3);
    let receipt_log: Vec<_> = service.calls().iter().filter(|call| call.part == Part::Snapshot)
        .map(|call| call.detail.as_str()).collect();
    assert_eq!(receipt_log, ["receipt fixture-app-a #1", "receipt fixture-app-b #2",
        "receipt fixture-app-a #1 + 1 synced files"]);
    let logged = service.calls().len();
    service = service.restart();
    assert_eq!((service.calls().len(), service.state()), (logged, partial));
    // Only a new explicit call completes the batch; the spent fault does not recur.
    assert_eq!(service.remove_package("fixture-apps").unwrap()[0].app_id, "fixture-app-b");
    assert!(service.state().receipts.is_empty());
}

#[test]
fn flatpak_scope() {
    let mut service = Service::default();
    service.flatpak_deploy(Scope::User, REF, "user-1").unwrap();
    // The same ref is unknown in the system installation until deployed there.
    assert_eq!(service.flatpak_commit(Scope::System, REF).unwrap(), None);
    service.flatpak_deploy(Scope::System, REF, "system-1").unwrap();
    service.flatpak_deploy(Scope::User, REF, "user-2").unwrap();
    assert_eq!(service.flatpak_commit(Scope::User, REF).unwrap().as_deref(), Some("user-2"));
    assert_eq!(service.flatpak_commit(Scope::System, REF).unwrap().as_deref(), Some("system-1"));
    assert_eq!(service.state().flatpaks.len(), 2);
    // Every write names its own installation; neither sees the other's commit.
    let writes: Vec<_> = service.calls().iter().filter(|call| call.effect == Effect::Write)
        .map(|call| call.detail.as_str()).collect();
    assert_eq!(writes, ["commit User app/example/Doc user-1",
        "commit System app/example/Doc system-1", "commit User app/example/Doc user-2"]);
}

#[test]
fn snapshot_identity() {
    let mut service = Service::default();
    let save = |service: &mut Service, digest: &str| {
        service.save_receipt("fixture-app", "yuos-app-fixture", "1.0", digest).unwrap()
    };
    let (first, none) = save(&mut service, "digest-a");
    assert_eq!((none, first.serial), (None, 1));
    // The same version and bytes are reinstalled: content cannot tell the receipts apart.
    let (second, old) = save(&mut service, "digest-a");
    assert_eq!(old, Some(first.clone()));
    assert_ne!(second, first);
    assert_eq!((&second.package, &second.release_version, &second.content_digest, &second.synced_files),
        (&first.package, &first.release_version, &first.content_digest, &first.synced_files));
    // Only the new receipt is current, and a removal reports exactly which one went.
    assert_eq!(service.receipt("fixture-app"), Some(&second));
    service.clock.advance(60);
    let (third, old) = save(&mut service, "digest-b");
    assert_eq!((old, third.serial, third.installed_at), (Some(second.clone()), 3, 60));
    assert_eq!(service.remove_package("yuos-app-fixture").unwrap(), [third]);
    assert_eq!(service.receipt("fixture-app"), None);
}

#[test]
fn channel_binding() {
    let context = |owner: u32, session: &str| Context {
        owner, session: session.into(), grant: format!("grant-{session}"), invocation: INVOCATION.into(),
    };
    let (public, gui) = (context(1000, "public"), context(1001, "gui"));
    let mut service = Service::default();
    let public_binding = service.bind(Channel::Public, public.clone());
    let gui_binding = service.bind(Channel::GuiPrivate, gui.clone());
    assert_ne!(public_binding, gui_binding);
    // One number, two contexts: each channel observes only its own.
    assert_eq!(service.contexts(Channel::Public, INVOCATION), [public.clone()]);
    assert_eq!(service.contexts(Channel::GuiPrivate, INVOCATION), [gui.clone()]);
    let retained = service.retained(INVOCATION);
    assert!(retained.contains(&(Channel::Public, public.clone()))
        && retained.contains(&(Channel::GuiPrivate, gui)));
    // The same identity on the other channel is still another binding.
    assert_ne!(service.bind(Channel::GuiPrivate, public.clone()), public_binding);
    assert_eq!(service.contexts(Channel::Public, "ffffffffffffffffffffffffffffffff"), []);
}

#[test]
fn clock_control() {
    let mut service = Service::default();
    service.flatpak_commit(Scope::User, REF).unwrap();
    service.clock.advance(45);
    service.save_receipt("fixture-app", "yuos-app-fixture", "1.0", "digest").unwrap();
    service.clock.advance(1);
    service.flatpak_commit(Scope::User, REF).unwrap();
    // Stamps follow only the double's own clock; no wall time or waiting is involved.
    assert_eq!(service.calls().iter().map(|call| call.tick).collect::<Vec<_>>(), [0, 45, 46]);
    assert_eq!(service.receipt("fixture-app").unwrap().installed_at, 45);
    // Another double keeps its own clock, and past stamps do not move.
    assert_eq!((Service::default().clock, Clock::default()), (Clock(0), Clock(0)));
    service.clock.advance(600);
    assert_eq!(service.calls()[1].tick, 45);
}
