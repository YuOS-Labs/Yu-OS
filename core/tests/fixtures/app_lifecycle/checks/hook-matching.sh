#!/usr/bin/env bash
# Check the APT hook parser and effect matching. No live APT, broker, locks or package database.
# Use the actual parser and the part of gate up to (but excluding) source checks.
set -euo pipefail
[[ $(uname -s) == Linux && $EUID -ne 0 ]]
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
python3 - "$out" <<'PY'
from pathlib import Path
import json,sys
out = Path(sys.argv[1])
src = Path('core/src/yuosd')
backend = (src/'package_transactions/backend.rs').read_text()
protection = (src/'package_transactions/backend/protection.rs').read_text()
packages = (src/'packages.rs').read_text()

def section(s, start, end='\n}'):
    if s.count(start) != 1:
        raise ValueError(f'expected one {start}')
    a = s.index(start)
    b = s.index(end,a)
    return s[a:b] + ('\n}' if end=='\n}' else '') + '\n'

(out/'validators.rs').write_text(''.join(section(packages,m) for m in
    ['pub(crate) fn validate_package_name(', 'pub(crate) fn validate_version(', 'fn valid_name_component(']))
(out/'roots.rs').write_text(section(protection,'const BUILT_IN:', '/// Whether') +
    section(protection,'pub(super) fn check_roots('))
(out/'actions.rs').write_text('#[derive(Clone)]\n'+section(backend,'pub(super) struct Action {') +
    ''.join(section(backend,m) for m in ['fn version(', 'fn architecture(', 'fn hook_actions(', 'fn same_effect(']))
logic=section(backend,'let actual = hook_actions(lines)?;', 'let sources = if plan.delivery.packages.is_empty()')
(out/'match.rs').write_text('{\n'+logic+'Ok(())\n}')
cases=json.loads(Path('core/tests/fixtures/app_lifecycle/hook_cases.json').read_text())['cases']
errors={
    'normal':'', 'reordered':'', 'extra':'PROTECTED_DEPENDENCY:', 'first':'PROTECTED_DEPENDENCY:',
    'badHeader':'Package dispatch requires', 'badFields':'APT supplied an invalid concrete action',
    'duplicate':'APT supplied an unreviewed or duplicate removal', 'omitted':'APT omitted',
    'version':'APT changed', 'arch':'APT changed', 'configure':'APT supplied an unreviewed configure action'
}
if len(cases)!=len(errors) or {c['id'] for c in cases}!=set(errors):
    raise ValueError('unexpected hook case set')
with (out/'cases.rs').open('w') as f:
    for case in cases:
        name=case['id']
        args=','.join('remove('+','.join(json.dumps(a[k]) for k in ('package','version','arch'))+')'
                      for a in case['approved'])
        lines=json.dumps(case['lines'])
        if case['allow'] != (errors[name]==''):
            raise ValueError(name)
        print(f'#[test] fn fixture_{name}() {{ exercise(vec![{args}], &{lines}, {json.dumps(errors[name])}); }}',file=f)
PY
cat > "$out/replay.rs" <<'RS'
#![allow(non_snake_case)]
mod yuosd { pub mod packages { include!("validators.rs"); } }
mod replay {
    use std::{collections::BTreeSet, path::{Path,PathBuf}};
    include!("actions.rs");
    mod protection {
        use super::Action;
        include!("roots.rs");
    }
    // A single synthetic local file represents the selected archive.
    struct Identity {package:String,version:String,architecture:String}
    struct Package {identity:Identity,file:String,size:u64,sha256:String}
    struct Delivery {packages:Vec<Package>}
    struct Plan {actions:Vec<Action>,delivery:Delivery}
    fn cache(_: &str) -> Result<PathBuf,String> {std::env::current_dir().map_err(|e|e.to_string())}
    mod debian {
        pub fn file_binding(_: &std::path::Path) -> Result<(u64,String),String> {
            Ok((0,"fixture".into()))
        }
    }
    fn check(plan:&Plan,lines:&[String]) -> Result<(),String> {
        let id="fixture";
        include!("match.rs")
    }
    fn remove(package:&str, version:&str, arch:&str) -> Action {
        Action {package:package.into(), old_version:Some(version.into()), old_architecture:Some(arch.into()),
            version:None, architecture:None, query:package.into(), purge:false}
    }
    fn exercise(actions:Vec<Action>, lines:&[&str], expected:&str) {
        let packages=actions.iter().filter_map(|a|Some(Package{
            identity:Identity{package:a.package.clone(),version:a.version.clone()?,architecture:a.architecture.clone()?},
            file:"example.deb".into(),size:0,sha256:"fixture".into()
        })).collect();
        let actual=check(&Plan{actions,delivery:Delivery{packages}},&lines.iter().map(|s|s.to_string()).collect::<Vec<_>>());
        if expected.is_empty() {actual.unwrap()} else {
            let msg=actual.unwrap_err();
            assert!(msg.starts_with(expected),"expected {expected}, got {msg}");
        }
    }
    include!("cases.rs");

    #[test]
    fn removal_protocol_does_not_assert_purge_intent() {
        let rows=hook_actions(&["VERSION 3".into(),"".into(),
            "yuos-desktop - - none = - - none **REMOVE**".into()]).unwrap();
        let [(actual, target)] = rows.as_slice() else { panic!("expected one action") };
        assert_eq!(target,"**REMOVE**");
        assert!(actual.query.is_empty() && !actual.purge);
        let mut approved=actual.clone();
        approved.query="yuos-desktop:amd64".into();
        approved.purge=true;
        assert!(same_effect(&approved,actual));
        // The baseline rejects this at the built-in list before consulting the plan.
        exercise(vec![approved],&["VERSION 3","","yuos-desktop - - none = - - none **REMOVE**"],
            "PROTECTED_DEPENDENCY:");
    }

    #[test]
    fn extra_non_root_is_rejected_by_matching() {
        exercise(vec![remove("example-editor","2","amd64")], &["VERSION 3","",
            "example-editor 2 amd64 none > - - none **REMOVE**",
            "example-other 1 amd64 none > - - none **REMOVE**"], "APT changed");
    }
    #[test]
    fn two_architectures_have_distinct_indices() {
        exercise(vec![remove("example-editor","2","amd64"),remove("example-editor","2","arm64")],
            &["VERSION 3","","example-editor 2 arm64 same > - - none **REMOVE**",
              "example-editor 2 amd64 same > - - none **REMOVE**"], "");
    }
    #[test]
    fn configure_is_not_counted_as_an_unpack() {
        let mut a=remove("example-editor","1","amd64");
        a.version=Some("2".into());
        a.architecture=Some("amd64".into());
        let unpack="example-editor 1 amd64 none < 2 amd64 none example.deb";
        let configure="example-editor 1 amd64 none < 2 amd64 none **CONFIGURE**";
        exercise(vec![a.clone()],&["VERSION 3","",configure],"APT omitted");
        exercise(vec![a.clone()],&["VERSION 3","",unpack,configure],"");
        // Current behavior, not an assertion that duplicate configuration is desirable.
        exercise(vec![a.clone()],&["VERSION 3","",unpack,configure,configure],"");
        exercise(vec![a],&["VERSION 3","",unpack,unpack],"APT supplied an unreviewed or duplicate unpack");
    }
}
RS
rustc --edition 2024 --test "$out/replay.rs" -o "$out/check"
(cd "$out" && touch example.deb && ./check --test-threads=1)
