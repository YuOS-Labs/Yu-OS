use serde_json::{Value, json};

const HELPER: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/src/yuosd/packages/flatpak_transaction.py"
));
/// A stand-in for libflatpak. Its refs and remotes come from the argument of the process.
const LIBRARY: &str = r#"
import json as _json, sys as _sys, types as _types
_data = _json.loads(_sys.argv[1])
class _Ref:
    def __init__(self, item): self.item = item
    def format_ref(self): return self.item["ref"]
    def get_name(self): return self.item["ref"].split("/")[1]
    def get_arch(self): return self.item["ref"].split("/")[2]
    def get_branch(self): return self.item["ref"].split("/")[3]
    def get_kind(self): return "app" if self.item["ref"].startswith("app/") else "runtime"
    def get_origin(self): return self.item["origin"]
    def get_commit(self): return self.item["commit"]
    def get_appdata_version(self): return self.item["version"]
    def get_eol(self): return None
    def get_eol_rebase(self): return None
class _Remote:
    def __init__(self, item): self.item = item
    def get_name(self): return self.item["name"]
    def get_url(self): return "https://example.org/repo"
    def get_disabled(self): return self.item["disabled"]
    def get_gpg_verify(self): return True
class _Installation:
    def __init__(self, scope): self.data = _data[scope]
    def list_installed_refs(self, _=None): return [_Ref(item) for item in self.data["installed"]]
    def list_installed_refs_by_kind(self, kind, _=None):
        return [ref for ref in self.list_installed_refs() if ref.get_kind() == kind]
    def list_remotes(self, _=None): return [_Remote(item) for item in self.data["remotes"]]
    def list_remote_refs_sync_full(self, name, *_):
        return [_Ref(item) for item in self.data["available"] if item["origin"] == name]
_flatpak = _types.SimpleNamespace(
    RefKind=_types.SimpleNamespace(APP="app", RUNTIME="runtime"),
    QueryFlags=lambda value: value, get_default_arch=lambda: "x86_64",
    Installation=_types.SimpleNamespace(
        new_user=lambda _: _Installation("user"), new_system=lambda _: _Installation("system")))
_repository = _types.ModuleType("gi.repository")
_repository.Flatpak = _flatpak
_repository.GLib = _types.SimpleNamespace(Error=type("Error", (Exception,), {}))
_gi = _types.ModuleType("gi")
_gi.require_version = lambda *_: None
_gi.repository = _repository
_sys.modules.update({"gi": _gi, "gi.repository": _repository})
"#;

/// A commit of 64 hexadecimal digits that are easy to tell apart.
fn commit(digit: char) -> String {
    digit.to_string().repeat(64)
}

fn item(reference: &str, origin: Value, digit: char, version: Value) -> Value {
    json!({"ref": reference, "origin": origin, "commit": commit(digit), "version": version})
}

/// Runs the real helper on the given installations and returns its reply, or `None` if it failed.
fn helper(installations: &Value, request: &Value) -> Option<Value> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new("/usr/bin/python3")
        .args(["-I", "-B", "-c", &format!("{LIBRARY}\n{HELPER}")])
        .arg(installations.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    writeln!(input, "{request}").unwrap();
    drop(input);
    let output = child.wait_with_output().unwrap();
    if !output.status.success() {
        return None;
    }
    Some(serde_json::from_slice(&output.stdout).unwrap())
}

fn installation(installed: &[Value]) -> Value {
    json!({
        "installed": installed,
        "remotes": [{"name": "flathub", "disabled": false}, {"name": "old", "disabled": true}],
        "available": [item("app/org.example.Notes/x86_64/stable", json!("flathub"), 'e', Value::Null)],
    })
}

/// One application each: ordinary, from a disabled remote, from none, and of another architecture.
fn mixed() -> Value {
    json!({
        "user": installation(&[
            item("app/org.example.Notes/x86_64/stable", json!("flathub"), 'a', json!("1.2")),
            item("app/org.example.Notes/x86_64/beta", json!("old"), 'b', Value::Null),
            item("runtime/org.example.Platform/x86_64/stable", json!("flathub"), 'c', Value::Null),
            item("app/org.example.Clock/i386/stable", Value::Null, 'd', json!("3")),
            item("app/org.example.clock/x86_64/stable", json!("gone"), '1', json!("")),
            item("app/org.example.Zoom/x86_64/stable", json!(""), '2', json!("测".repeat(128))),
            item("app/org.example.Atlas/x86_64/stable", Value::Null, '3', json!("测".repeat(129))),
        ]),
        "system": installation(&[
            item("app/org.example.Notes/x86_64/stable", json!("flathub"), 'f', json!("1.1")),
        ]),
    })
}

#[test]
fn the_helper_keeps_the_replies_of_the_older_modes() {
    let installations = mixed();
    let ask = |mode| helper(&installations, &json!({"mode": mode, "scope": "user"})).unwrap();
    let app = |candidate: Value| {
        json!({"apps": [{
            "id": "org.example.Notes", "ref": "app/org.example.Notes/x86_64/stable",
            "remote": "flathub", "installed": "1.2", "candidate": candidate,
        }]})
    };
    assert_eq!(ask("installed"), app(Value::Null));
    assert_eq!(ask("updates"), app(json!("eeeeeeeeeeee")));
    // An unknown mode fails even with everything that another mode needs.
    let unknown = json!({"mode": "deploy", "scope": "user", "target": {"scope": "user"}});
    assert!(helper(&installations, &unknown).is_none());
}
