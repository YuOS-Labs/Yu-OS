"""App main resolves to coherent build snapshots without a runtime fallback."""

import fnmatch
from datetime import datetime, timedelta, timezone
from email.utils import format_datetime
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

import pytest


ROOT = Path(__file__).resolve().parents[3]


SPEC = importlib.util.spec_from_file_location("app_sources", ROOT / "scripts" / "app_sources.py")
sources = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(sources)
PACKAGE_SPEC = importlib.util.spec_from_file_location("app_packages", ROOT / "scripts/app_packages.py")
packages = importlib.util.module_from_spec(PACKAGE_SPEC)
PACKAGE_SPEC.loader.exec_module(packages)


@pytest.fixture(scope="module")
def published_source():
    return sources.prepare_sources(sources.read_lock())


@pytest.fixture
def locked_source(tmp_path, monkeypatch):
    monkeypatch.delenv(sources.SOURCE_LOCK_ENV, raising=False)
    upstream = tmp_path / "upstream"
    upstream.mkdir()
    git = ["git", "-C", str(upstream)]
    subprocess.run([*git, "init", "--quiet"], check=True)
    subprocess.run([*git, "config", "user.name", "Fixture"], check=True)
    subprocess.run([*git, "config", "user.email", "fixture@example.invalid"], check=True)
    (upstream / "tools").mkdir()
    (upstream / "tools" / "stage.py").write_text(
        'import pathlib, sys\n'
        'root = pathlib.Path(sys.argv[sys.argv.index("--root") + 1])\n'
        '(root / "usr/lib/yuos/apps/mail-ai").mkdir(parents=True)\n'
        'print(\'["mail-ai"]\')\n'
    )
    app = upstream / "products/mail/apps/mail-ai"
    app.mkdir(parents=True)
    (app / "app.json").write_text('{"id":"mail-ai"}')
    (upstream / "products/mail/package.json").write_text('{"apps":["apps/mail-ai"]}')
    subprocess.run([*git, "add", "tools/stage.py", "products/mail"], check=True)
    subprocess.run([*git, "commit", "--quiet", "-m", "fixture"], check=True)
    revision = subprocess.check_output([*git, "rev-parse", "HEAD"], text=True).strip()
    root = tmp_path / "os"
    (root / "packaging").mkdir(parents=True)
    lock = {"version": 1, "repository": str(upstream), "revision": revision,
            "products": ["mail"], "apps": ["mail-ai"]}
    (root / "packaging" / "apps.lock.json").write_text(json.dumps(lock))
    monkeypatch.setattr(sources, "ROOT", root)
    return root, lock


@pytest.fixture
def main_source(locked_source):
    root, locked = locked_source
    subprocess.run(["git", "-C", locked["repository"], "branch", "-M", "main"], check=True)
    selection = {key: value for key, value in locked.items() if key != "revision"}
    selection.update(version=2, branch="main")
    (root / "packaging/apps.lock.json").write_text(json.dumps(selection))
    return root, selection


def advance_source(selection, text):
    upstream = Path(selection["repository"])
    (upstream / "source-version").write_text(text)
    git = ["git", "-C", str(upstream)]
    subprocess.run([*git, "add", "--", "source-version"], check=True)
    subprocess.run([*git, "commit", "--quiet", "-m", text], check=True)
    return subprocess.check_output([*git, "rev-parse", "HEAD"], text=True).strip()


def test_main_refreshes_without_editing_selection_or_previous_snapshot(main_source):
    root, selection = main_source
    original = (root / "packaging/apps.lock.json").read_bytes()
    first = sources.prepare_sources(selection)
    first_manifest = (first / "products/mail/apps/mail-ai/app.json").read_bytes()
    latest = advance_source(selection, "next-main")
    second = sources.prepare_sources(sources.read_lock())
    assert second.name == latest
    assert second != first
    assert (second / "source-version").read_text() == "next-main"
    assert not (first / "source-version").exists()
    assert (first / "products/mail/apps/mail-ai/app.json").read_bytes() == first_manifest
    assert (root / "packaging/apps.lock.json").read_bytes() == original
    resolved = json.loads((root / "build/app-sources/resolved.json").read_text())
    assert resolved["version"] == 1
    assert resolved["branch"] == "main"
    assert resolved["revision"] == latest


def test_main_does_not_follow_another_branch(main_source):
    _, selection = main_source
    first = sources.prepare_sources(selection)
    subprocess.run(["git", "-C", selection["repository"], "checkout", "-qb", "other"], check=True)
    other = advance_source(selection, "other-branch")
    assert other != first.name
    assert sources.prepare_sources(selection) == first


def test_failed_main_resolution_does_not_use_cached_source(main_source):
    root, selection = main_source
    source = sources.prepare_sources(selection)
    recorded = (root / "build/app-sources/resolved.json").read_bytes()
    subprocess.run(["git", "-C", selection["repository"], "branch", "-m", "gone"], check=True)
    with pytest.raises(subprocess.CalledProcessError):
        sources.prepare_sources(selection)
    assert source.is_dir()
    assert (root / "build/app-sources/resolved.json").read_bytes() == recorded


def test_main_rejects_modified_snapshot_instead_of_resetting_it(main_source):
    _, selection = main_source
    source = sources.prepare_sources(selection)
    changed = source / "products/mail/apps/mail-ai/app.json"
    changed.write_text('{"modified": true}')
    with pytest.raises(RuntimeError, match="modified"):
        sources.prepare_sources(selection)
    assert changed.read_text() == '{"modified": true}'


def test_one_build_keeps_its_resolved_main_after_upstream_advances(main_source, tmp_path, monkeypatch):
    root, selection = main_source
    first = sources.prepare_sources(selection)
    snapshot = tmp_path / "build-source.json"
    sources.write_lock(snapshot, sources.resolved_lock(selection, first))
    latest = advance_source(selection, "newer-main")
    monkeypatch.setenv(sources.SOURCE_LOCK_ENV, str(snapshot))
    assert sources.prepare_sources(sources.read_lock()) == first
    assert sources.stage_products(tmp_path / "stage") == ["mail-ai"]
    assert sources.read_lock()["revision"] == first.name
    monkeypatch.delenv(sources.SOURCE_LOCK_ENV)
    assert sources.prepare_sources(sources.read_lock()).name == latest
    assert json.loads((root / "packaging/apps.lock.json").read_text()) == selection


def test_main_cli_records_one_snapshot_for_all_build_steps(main_source, tmp_path):
    root, selection = main_source
    script = root / "scripts/app_sources.py"
    script.parent.mkdir()
    shutil.copy2(ROOT / "scripts/app_sources.py", script)
    snapshot = tmp_path / "package/app-sources.json"
    stage = tmp_path / "stage"
    result = subprocess.run(
        [sys.executable, str(script), "--write-lock", str(snapshot), "--stage", str(stage)],
        capture_output=True, text=True,
    )
    assert result.returncode == 0, result.stderr
    assert result.stdout.strip() == "1"
    resolved = json.loads(snapshot.read_text())
    assert resolved["version"] == 1 and resolved["branch"] == "main"
    assert (stage / "usr/lib/yuos/apps/mail-ai").is_dir()
    latest = advance_source(selection, "after-build-start")
    assert latest != resolved["revision"]
    reused = subprocess.run(
        [sys.executable, str(script), "--app-path", "mail-ai"],
        env={**os.environ, sources.SOURCE_LOCK_ENV: str(snapshot)},
        capture_output=True, text=True,
    )
    assert reused.returncode == 0, reused.stderr
    assert Path(reused.stdout.strip()) == (
        root / "build/app-sources" / resolved["revision"] / "products/mail/apps/mail-ai"
    )


@pytest.mark.parametrize("field,value", [
    ("branch", "other"), ("repository", "another-repository"), ("apps", ["other-app"]),
])
def test_prepared_snapshot_must_match_source_selection(main_source, tmp_path, monkeypatch, field, value):
    _, selection = main_source
    source = sources.prepare_sources(selection)
    resolved = sources.resolved_lock(selection, source)
    resolved[field] = value
    snapshot = tmp_path / "wrong-source.json"
    sources.write_lock(snapshot, resolved)
    monkeypatch.setenv(sources.SOURCE_LOCK_ENV, str(snapshot))
    with pytest.raises(ValueError, match="do not match"):
        sources.read_lock()


@pytest.mark.parametrize("change", [
    {"branch": "other"}, {"revision": "a" * 40}, {"version": 3},
])
def test_main_selection_rejects_ambiguous_or_unsupported_inputs(main_source, change):
    root, selection = main_source
    (root / "packaging/apps.lock.json").write_text(json.dumps({**selection, **change}))
    with pytest.raises(ValueError):
        sources.read_lock()


def test_staging_uses_exact_locked_source(locked_source, tmp_path):
    _, lock = locked_source
    target = tmp_path / "stage"
    assert sources.stage_products(target) == ["mail-ai"]
    assert (target / "usr/lib/yuos/apps/mail-ai").is_dir()
    cached = sources.prepare_sources(lock)
    assert subprocess.check_output(
        ["git", "-C", str(cached), "rev-parse", "HEAD"], text=True
    ).strip() == lock["revision"]


def test_modified_cached_source_is_rejected(locked_source):
    _, lock = locked_source
    cached = sources.prepare_sources(lock)
    (cached / "tools" / "stage.py").write_text("raise RuntimeError('modified')\n")
    with pytest.raises(RuntimeError, match="modified"):
        sources.prepare_sources(lock)


def _pin_fixture(root, lock, *paths):
    git = ["git", "-C", lock["repository"]]
    subprocess.run([*git, "add", "--", *paths], check=True)
    subprocess.run([*git, "commit", "--quiet", "-m", "shared staging fixture"], check=True)
    lock["revision"] = subprocess.check_output([*git, "rev-parse", "HEAD"], text=True).strip()
    (root / "packaging/apps.lock.json").write_text(json.dumps(lock))


def test_moving_branch_is_not_a_valid_pin(locked_source):
    root, lock = locked_source
    lock["revision"] = "main"
    (root / "packaging" / "apps.lock.json").write_text(json.dumps(lock))
    with pytest.raises(ValueError, match="full Git revision"):
        sources.read_lock()


@pytest.mark.parametrize("value", ["mail", [], [{}], ["mail", "mail"], ["../mail"]])
def test_invalid_product_list_is_rejected(locked_source, value):
    root, lock = locked_source
    lock["products"] = value
    (root / "packaging" / "apps.lock.json").write_text(json.dumps(lock))
    with pytest.raises(ValueError, match="products"):
        sources.read_lock()


@pytest.mark.parametrize("value", [
    "document-engine", [{}], ["document-engine", "document-engine"], ["../document-engine"],
])
def test_invalid_capability_list_is_rejected(locked_source, value):
    root, lock = locked_source
    lock["capabilities"] = value
    (root / "packaging/apps.lock.json").write_text(json.dumps(lock))
    with pytest.raises(ValueError, match="capabilities"):
        sources.read_lock()


def test_optional_capabilities_preserve_version_one_product_locks(locked_source):
    root, lock = locked_source
    assert sources.declared_sources(sources.read_lock()) == [("product", "mail")]
    lock["capabilities"] = []
    (root / "packaging/apps.lock.json").write_text(json.dumps(lock))
    assert sources.declared_sources(sources.read_lock()) == [("product", "mail")]


def test_duplicate_group_name_across_kinds_is_rejected(locked_source):
    root, lock = locked_source
    lock["capabilities"] = ["mail"]
    (root / "packaging/apps.lock.json").write_text(json.dumps(lock))
    with pytest.raises(ValueError, match="Duplicate source group"):
        sources.read_lock()


@pytest.fixture(params=[
    ("document-engine", "doc"), ("storage-sdk", "db"), ("storage-sdk", "kv"), ("http", "net"),
    ("ai-helpers", "summarize"),
])
def capability_source(locked_source, request):
    root, lock = locked_source
    upstream = Path(lock["repository"])
    group_name, app_id = request.param
    group = upstream / "capabilities" / group_name
    app = group / "apps" / app_id
    app.mkdir(parents=True)
    (group / "package.json").write_text(json.dumps({
        "kind": "shared-capability-client", "apps": [f"apps/{app_id}"],
    }))
    (app / "app.json").write_text(json.dumps({"id": app_id}))
    (upstream / "tools/stage.py").write_text(
        'import json, pathlib, shutil, sys\n'
        'kind = sys.argv[sys.argv.index("--kind") + 1] if "--kind" in sys.argv else "product"\n'
        'source = pathlib.Path(__file__).parents[1] / {"product":"products","capability":"capabilities"}[kind] / sys.argv[1]\n'
        'root = pathlib.Path(sys.argv[sys.argv.index("--root") + 1])\n'
        'selected = sys.argv[sys.argv.index("--apps") + 1:] if "--apps" in sys.argv else None\n'
        'installed = []\n'
        'for relative in json.loads((source / "package.json").read_text())["apps"]:\n'
        '    app = source / relative\n'
        '    identity = json.loads((app / "app.json").read_text())["id"]\n'
        '    if selected is None or identity in selected:\n'
        '        shutil.copytree(app, root / "usr/lib/yuos/apps" / app.name)\n'
        '        installed.append(identity)\n'
        'print(json.dumps(installed))\n'
    )
    git = ["git", "-C", str(upstream)]
    subprocess.run([*git, "add", f"capabilities/{group_name}", "tools/stage.py"], check=True)
    subprocess.run([*git, "commit", "--quiet", "-m", "capability fixture"], check=True)
    lock["revision"] = subprocess.check_output([*git, "rev-parse", "HEAD"], text=True).strip()
    lock["capabilities"] = [group_name]
    lock["apps"].append(app_id)
    (root / "packaging/apps.lock.json").write_text(json.dumps(lock))
    partition = root / "packaging/deb/yuos-desktop/apps.list"
    partition.parent.mkdir(parents=True)
    partition.write_text("desktop-fixture\n")
    return root, lock


def test_capability_uses_its_explicit_immutable_root_and_agent_partition(capability_source, tmp_path):
    root, lock = capability_source
    group, app_id = lock["capabilities"][0], lock["apps"][-1]
    assert sources.declared_sources(lock) == [("product", "mail"), ("capability", group)]
    assert sources.stage_products(tmp_path / "all") == ["mail-ai", app_id]
    assert sources.stage_products(tmp_path / "agent", "agent") == ["mail-ai", app_id]
    assert sources.stage_products(tmp_path / "desktop", "desktop") == []
    assert sources.app_path(app_id) == (
        root / "build/app-sources" / lock["revision"] / "capabilities" / group / "apps" / app_id
    )
    assert not (tmp_path / "desktop/usr/lib/yuos/apps" / app_id).exists()


def test_missing_capability_never_uses_local_os_or_product_source(capability_source, monkeypatch):
    root, lock = capability_source
    group, app_id = lock["capabilities"][0], lock["apps"][-1]
    source = sources.prepare_sources(lock)
    for alternate in (root / "apps" / app_id, source / "products" / group / "apps" / app_id):
        alternate.mkdir(parents=True)
        (alternate / "app.json").write_text(json.dumps({"id": app_id}))
    (source / "capabilities" / group / "package.json").unlink()
    monkeypatch.setattr(sources, "prepare_sources", lambda _: source)
    with pytest.raises(RuntimeError, match="Locked capability source package is missing"):
        sources.app_path(app_id)


@pytest.mark.parametrize("change", ["kind", "duplicate", "traversal", "missing", "native", "dependency"])
def test_capability_contract_errors_fail_before_staging(capability_source, monkeypatch, tmp_path, change):
    _, lock = capability_source
    group, app_id = lock["capabilities"][0], lock["apps"][-1]
    source = sources.prepare_sources(lock)
    path = source / "capabilities" / group / "package.json"
    package = json.loads(path.read_text())
    if change == "kind":
        package["kind"] = "product"
    elif change == "duplicate":
        package["apps"].append(f"apps/{app_id}")
    elif change == "traversal":
        package["apps"] = [f"apps/../{app_id}"]
    elif change == "missing":
        package["apps"] = ["apps/missing"]
    elif change == "native":
        package["native"] = {}
    else:
        package["python_dependencies"] = [
            {"kind": "product", "name": "unlocked", "library": "yuos_files", "apps": [app_id]},
        ]
    path.write_text(json.dumps(package))
    monkeypatch.setattr(sources, "prepare_sources", lambda _: source)
    with pytest.raises((ValueError, RuntimeError), match="kind|Duplicate|layout|missing|native|locked source"):
        sources.stage_products(tmp_path / "stage")
    assert not (tmp_path / "stage").exists()


def test_native_preparation_does_not_invent_capability_components(capability_source):
    _, lock = capability_source
    destination = sources.prepare_native()
    assert (destination / "revision").read_text().strip() == lock["revision"]
    assert json.loads((destination / "native-libraries.json").read_text())["libraries"] == {}
    assert not (destination / lock["capabilities"][0]).exists()
    assert not (destination / "doc").exists()


def test_unexpected_installed_identity_is_rejected(locked_source, tmp_path):
    root, lock = locked_source
    lock["apps"] = ["unexpected"]
    (root / "packaging" / "apps.lock.json").write_text(json.dumps(lock))
    with pytest.raises(RuntimeError, match="identities"):
        sources.stage_products(tmp_path / "stage")


def test_os_installer_owns_shared_desktop_policy_without_app_sources():
    source = ROOT / "rootfs/features/desktop/overlay/usr/share/polkit-1"
    import xml.etree.ElementTree as ET

    action = ET.parse(source / "actions/com.yuos.Settings.Users.policy").find("action")
    assert action.get("id") == "com.yuos.Settings.Users.Admin"
    assert {node.tag: node.text for node in action.find("defaults")} == {
        "allow_any": "no", "allow_inactive": "no", "allow_active": "auth_admin_keep",
    }


@pytest.mark.parametrize("relative", [
    "usr/lib/yuos/apps/alpha/app.json",
    "usr/lib/yuos/python/yuos_files/document.py",
    "usr/share/applications/com.yuos.Files.desktop",
    "usr/bin/yuos-edit",
])
def test_os_package_refuses_app_support_library_and_native_resource_ownership(tmp_path, relative):
    stage = tmp_path / "stage"
    sdk = stage / "usr/lib/yuos/python/yuos_sdk/__init__.py"
    sdk.parent.mkdir(parents=True)
    sdk.write_text("OS-owned public SDK\n")
    packages.check_stage(stage, {})
    payload = stage / relative
    payload.parent.mkdir(parents=True, exist_ok=True)
    payload.write_text("App-owned bytes\n")
    with pytest.raises(ValueError, match="still owns"):
        packages.check_stage(stage, {relative: "yuos-app-fixture"})
    assert payload.read_text() == "App-owned bytes\n"


def test_desktop_shell_uses_system_tree_not_app_payload(tmp_path):
    stage = tmp_path / "stage"
    system_shell = stage / "usr/lib/yuos/system-desktop/app.json"
    system_shell.parent.mkdir(parents=True)
    system_shell.write_text("OS-owned shell\n")
    packages.check_stage(stage, {})
    old_shell = stage / "usr/lib/yuos/apps/desktop-shell/app.json"
    old_shell.parent.mkdir(parents=True)
    old_shell.write_text("retired App shell\n")
    with pytest.raises(ValueError, match="still owns"):
        packages.check_stage(stage, {})


@pytest.fixture
def apt_selection(tmp_path, monkeypatch):
    root = tmp_path / "os"
    (root / "packaging/deb/yuos-desktop").mkdir(parents=True)
    (root / "packaging/apps.lock.json").write_text(json.dumps({"apps": ["alpha", "beta", "native"]}))
    (root / "packaging/deb/yuos-desktop/apps.list").write_text("native\n")
    monkeypatch.setattr(packages, "ROOT", root)
    configuration = {"headless_set": "yuos-apps-agent", "desktop_extras": ["yuos-app-mail-desktop"]}
    runtime = "yuos-core"
    records = [
        {"Package": "yuos-apps-agent", "Version": "0.2.1", "Depends": "yuos-app-alpha, yuos-cap-beta"},
        {"Package": "yuos-apps-desktop", "Version": "0.2.1", "Depends": "yuos-apps-agent, yuos-app-native-desktop"},
        {"Package": "yuos-app-alpha", "Version": "0.2.1", "X-YuOS-App-Ids": "alpha",
         "Depends": runtime + ", yuos-cap-beta"},
        {"Package": "yuos-cap-beta", "Version": "0.2.1", "X-YuOS-App-Ids": "beta",
         "Depends": runtime},
        {"Package": "yuos-app-native-desktop", "Version": "0.2.1", "X-YuOS-App-Ids": "native",
         "Depends": runtime},
        {"Package": "yuos-app-desktop-shell", "Version": "0.2.1", "X-YuOS-App-Ids": "desktop-shell",
         "Depends": runtime},
        {"Package": "yuos-app-mail-desktop", "Version": "0.2.1", "Depends": runtime},
    ]
    return records, configuration


def test_official_package_selection_resolves_without_a_desktop(apt_selection):
    records, configuration = apt_selection
    agent = packages.selection(records, "agent", configuration)
    assert {record["Package"] for record in agent} == {
        "yuos-apps-agent", "yuos-app-alpha", "yuos-cap-beta",
    }
    desktop = packages.selection(records, "desktop", configuration)
    assert {record["Package"] for record in desktop} == {
        *(record["Package"] for record in agent), "yuos-app-native-desktop", "yuos-app-mail-desktop",
    }
    with pytest.raises(ValueError, match="Missing"):
        packages.selection([record for record in records if record["Package"] != "yuos-cap-beta"],
                           "agent", configuration)
    records[2]["Depends"] = "yuos-cap-beta"
    with pytest.raises(ValueError, match="yuos-core"):
        packages.selection(records, "agent", configuration)


def test_official_package_selection_refuses_duplicate_or_incomplete_identity_owners(apt_selection):
    records, configuration = apt_selection
    records[3]["X-YuOS-App-Ids"] = "alpha"
    with pytest.raises(ValueError, match="Multiple App"):
        packages.selection(records, "agent", configuration)
    records[3]["X-YuOS-App-Ids"] = ""
    with pytest.raises(ValueError, match="retained identity"):
        packages.selection(records, "agent", configuration)


def test_official_native_selection_uses_the_retained_matching_product_version(apt_selection):
    records, configuration = apt_selection
    records.append({**records[2], "Version": "0.2.2"})
    records[4]["Depends"] += ", yuos-app-alpha (= 0.2.1)"
    assert next(record for record in packages.selection(records, "agent", configuration)
                if record["Package"] == "yuos-app-alpha")["Version"] == "0.2.2"
    assert next(record for record in packages.selection(records, "desktop", configuration)
                if record["Package"] == "yuos-app-alpha")["Version"] == "0.2.1"


def test_os_build_refuses_missing_official_artifacts_without_fetching_source(tmp_path):
    with pytest.raises(ValueError, match="Official App artifacts are required"):
        packages.check("agent", "amd64", tmp_path)
    assert list(tmp_path.iterdir()) == []
    result = subprocess.run(
        ["bash", str(ROOT / "packaging/deb/build-debs.sh"), "core"],
        capture_output=True, text=True, env={
            **os.environ, "YUOS_PACKAGE_VERSION": "1:0.0.9", "ARCH": "amd64",
            "YUOS_DEB_OUT_DIR": str(tmp_path / "debs"), "YUOS_DEB_STAGE_DIR": str(tmp_path / "staging"),
            "YUOS_APP_SOURCE_LOCK": str(tmp_path / "must-not-resolve-source.json"),
        },
    )
    assert result.returncode != 0
    assert "requires yuos-core/yuos-desktop >= 1:0.1.0" in result.stderr
    assert list(tmp_path.iterdir()) == []


def test_saved_app_apt_evidence_is_reauthenticated_and_fresh_before_use(tmp_path, monkeypatch):
    generation = tmp_path / "key-generation"
    generation.mkdir(mode=0o700)
    gpg = ["gpg", "--no-options", "--batch", "--homedir", str(generation)]
    subprocess.run([*gpg, "--pinentry-mode", "loopback", "--passphrase", "",
                    "--quick-generate-key", "Private App Consumer Fixture", "ed25519", "sign", "1d"],
                   check=True, capture_output=True)
    try:
        listing = subprocess.check_output([*gpg, "--with-colons", "--list-keys"], text=True)
        fingerprint = next(line.split(":")[9] for line in listing.splitlines() if line.startswith("fpr:"))
        key = tmp_path / "archive-key.asc"
        key.write_bytes(subprocess.check_output([*gpg, "--armor", "--export", fingerprint]))
        monkeypatch.setattr(packages, "ROOT", tmp_path)
        configuration = {
            "signing_key": "archive-key.asc", "signing_fingerprint": fingerprint,
            "suite": "trixie", "component": "main",
        }
        directory = tmp_path / "evidence"
        lists = directory / "state/lists"
        lists.mkdir(parents=True)
        index = lists / "fixture_binary-amd64_Packages"
        data = b"Package: yuos-app-fixture\nVersion: 0.2.1\nArchitecture: all\n\n"
        index.write_bytes(data)
        source = directory / "Release"
        issued = datetime.now(timezone.utc).replace(microsecond=0)

        def sign(start, end):
            source.write_text(
                f"Suite: trixie\nArchitectures: amd64 arm64\nComponents: main\n"
                f"Date: {format_datetime(start)}\nValid-Until: {format_datetime(end)}\n"
                f"SHA256:\n {packages.sha256(index)} {len(data)} main/binary-amd64/Packages\n"
            )
            subprocess.run([*gpg, "--yes", "--output", str(lists / "fixture_InRelease"),
                            "--clearsign", str(source)], check=True, capture_output=True)

        sign(issued, issued + timedelta(days=1))
        assert packages.authenticated_records(directory, "amd64", configuration) == [
            {"Package": "yuos-app-fixture", "Version": "0.2.1", "Architecture": "all"},
        ]
        index.write_bytes(data + b"changed index")
        with pytest.raises(ValueError, match="differs from its signed release"):
            packages.authenticated_records(directory, "amd64", configuration)
        index.write_bytes(data)
        sign(issued - timedelta(days=2), issued - timedelta(days=1))
        with pytest.raises(ValueError, match="stale"):
            packages.authenticated_records(directory, "amd64", configuration)
    finally:
        subprocess.run(["gpgconf", "--homedir", str(generation), "--kill", "gpg-agent"],
                       check=False, capture_output=True)


def test_official_package_bytes_have_one_dpkg_owner_and_never_own_the_os_sdk(tmp_path):
    archives = tmp_path / "archives"
    archives.mkdir()

    def build(name, relative, provides=""):
        stage = tmp_path / name
        (stage / "DEBIAN").mkdir(parents=True)
        (stage / "DEBIAN/control").write_text(
            f"Package: {name}\nVersion: 0.2.1\nArchitecture: all\n"
            "Maintainer: Fixture <fixture@example.invalid>\nDescription: Private ownership fixture\n"
            + (f"Provides: {provides}\n" if provides else "")
        )
        payload = stage / relative
        payload.parent.mkdir(parents=True)
        payload.write_bytes(b"fixture bytes")
        artifact = archives / (name + ".deb")
        subprocess.run(["dpkg-deb", "--root-owner-group", "--build", stage, artifact],
                       check=True, capture_output=True)
        return {
            "Package": name, "Version": "0.2.1", "Architecture": "all",
            "SHA256": packages.sha256(artifact), "Size": str(artifact.stat().st_size),
            **({"Provides": provides} if provides else {}),
        }

    common = "usr/lib/yuos/apps/alpha/main.py"
    first = build("yuos-app-alpha", common)
    assert packages.verify_packages(tmp_path, [first]) == {common: first["Package"]}
    duplicate = build("yuos-app-duplicate", common)
    with pytest.raises(ValueError, match="Multiple dpkg owners"):
        packages.verify_packages(tmp_path, [first, duplicate])
    sdk = build("yuos-app-bad-sdk", "usr/lib/yuos/python/yuos_sdk/__init__.py")
    with pytest.raises(ValueError, match="OS-owned SDK"):
        packages.verify_packages(tmp_path, [sdk])
    shell = build("yuos-app-bad-shell", "usr/lib/yuos/system-desktop/app.json")
    with pytest.raises(ValueError, match="OS-owned SDK"):
        packages.verify_packages(tmp_path, [shell])
    authority = build("yuos-app-bad-abi", "usr/share/yuos-fixture/not-an-authority",
                      "yuos-core")
    with pytest.raises(ValueError, match="cannot provide"):
        packages.verify_packages(tmp_path, [authority])
    (archives / (first["Package"] + ".deb")).write_bytes(b"changed")
    with pytest.raises(ValueError, match="changed official App artifact"):
        packages.verify_packages(tmp_path, [first])


def _app_payload(directory, *, source=False):
    entries = {}
    for path in [directory, *sorted(directory.rglob("*"))]:
        relative = path.relative_to(directory)
        if source and any(
            part in {"__pycache__", ".pytest_cache", "test", "tests", "conftest.py"}
            or any(fnmatch.fnmatch(part, pattern) for pattern in ("test_*.py", "*_test.py", "*.pyc", "*.pyo"))
            for part in relative.parts
        ):
            continue
        if path.is_symlink():
            value = ("symlink", os.readlink(path))
        elif path.is_file():
            value = ("file", path.read_bytes())
        elif path.is_dir():
            value = ("directory",)
        else:
            raise AssertionError(f"Unsupported App payload entry: {path}")
        entries[relative] = (path.lstat().st_mode, value)
    return entries


def test_published_capability_pin_stages_all_partitions(tmp_path):
    lock = sources.read_lock()
    assert lock["capabilities"] == ["document-engine", "storage-sdk", "http", "ai-helpers"]
    source = sources.prepare_sources(lock)
    lock = sources.resolved_lock(lock, source)
    snapshot = tmp_path / "selected-apps.json"
    sources.write_lock(snapshot, lock)
    expected = set(lock["apps"])
    desktop = expected & set(sources.desktop_apps())
    assert set(sources.stage_products(tmp_path / "all", lock=lock)) == expected
    assert set(sources.stage_products(tmp_path / "agent", "agent", lock=lock)) == expected - desktop
    assert set(sources.stage_products(tmp_path / "desktop", "desktop", lock=lock)) == desktop
    assert sources.app_path("doc", lock=lock) == source / "capabilities/document-engine/apps/doc"
    assert sources.app_path("db", lock=lock) == source / "capabilities/storage-sdk/apps/db"
    assert sources.app_path("kv", lock=lock) == source / "capabilities/storage-sdk/apps/kv"
    assert sources.app_path("net", lock=lock) == source / "capabilities/http/apps/net"
    assert sources.app_path("summarize", lock=lock) == source / "capabilities/ai-helpers/apps/summarize"
    assert not (ROOT / "apps").exists()
    for app_id in ("db", "kv", "net", "summarize"):
        assert app_id not in desktop
        assert not (tmp_path / "desktop/usr/lib/yuos/apps" / app_id).exists()

    staged = tmp_path / "agent-package"
    python = staged / "usr/lib/yuos/python"
    python.mkdir(parents=True)
    (staged / "usr/lib/yuos/apps").mkdir()
    for library in ("yuos-sdk/python/src/yuos_sdk",):
        shutil.copytree(ROOT / library, python / Path(library).name,
                        ignore=shutil.ignore_patterns("__pycache__", "test_*.py"))
    sources.stage_products(staged, "agent", lock=lock)
    assert json.loads(snapshot.read_text()) == lock
    for app_id, group in (
        ("doc", "document-engine"), ("db", "storage-sdk"), ("kv", "storage-sdk"), ("net", "http"),
        ("summarize", "ai-helpers"),
    ):
        original = source / "capabilities" / group / "apps" / app_id
        expected_ui = _app_payload(source / "capabilities" / group / "web")
        expected_ui.update({
            Path("shared") / path: entry
            for path, entry in _app_payload(source / "shared/web").items()
        })
        # Staging merges the shared translations into the App's own.
        expected_ui = {
            path: entry for path, entry in expected_ui.items() if "locales" not in path.parts
        }
        for partition_name in ("all", "agent", "agent-package"):
            installed = tmp_path / partition_name / "usr/lib/yuos/apps" / app_id
            code = {
                path: entry for path, entry in _app_payload(installed).items()
                if path != Path("web-ui.json") and path.parts[:1] != ("web",)
            }
            assert code == _app_payload(original, source=True)
            assert {
                path: entry for path, entry in _app_payload(installed / "web").items()
                if "locales" not in path.parts
            } == expected_ui
            descriptor = json.loads((installed / "web-ui.json").read_text())
            assert descriptor["schema"] == "yuos.web-app/v1"
            assert descriptor["app_id"] == app_id
            assert descriptor["source_kind"] == "capability"
            assert descriptor["source_name"] == group
            assert descriptor["entry"] == "web/index.html"
    parser = python / "yuos_files/document.py"
    assert parser.read_bytes() == (source / "products/files/python/yuos_files/document.py").read_bytes()
    manifests = list((staged / "usr/lib/yuos/apps").rglob("app.json"))
    assert len(manifests) == len(expected - desktop)
    assert {json.loads(path.read_text())["id"] for path in manifests} == (
        expected - desktop
    )


def test_native_inputs_follow_lock_updates_without_stale_files(locked_source):
    root, lock = locked_source
    upstream = Path(lock["repository"])
    (upstream / "tools/stage_native.py").write_text(
        'import json, pathlib, shutil, sys\n'
        'root = pathlib.Path(sys.argv[sys.argv.index("--root") + 1])\n'
        'product = sys.argv[1]\n'
        'shutil.copytree(pathlib.Path(__file__).parents[1] / "products" / product / "native", root / ("yuos-" + product))\n'
        'print(json.dumps(["yuos-" + product]))\n'
    )
    lock["products"] = ["editor", "files"]
    for product in lock["products"]:
        product_root = upstream / "products" / product
        (product_root / "native").mkdir(parents=True)
        (product_root / "native/Cargo.toml").write_text(product)
        (product_root / "package.json").write_text(json.dumps({
            "native": {f"yuos-{product}": "native"},
        }))
    native = upstream / "products/editor/native"
    (native / "Cargo.toml").write_text("first")
    (native / "removed.rs").write_text("old")
    git = ["git", "-C", str(upstream)]

    def publish():
        subprocess.run([*git, "add", "tools/stage_native.py", "products"], check=True)
        subprocess.run([*git, "commit", "--quiet", "-m", "native fixture"], check=True)
        lock["revision"] = subprocess.check_output([*git, "rev-parse", "HEAD"], text=True).strip()
        (root / "packaging/apps.lock.json").write_text(json.dumps(lock))

    publish()
    destination = sources.prepare_native()
    assert (destination / "yuos-files/Cargo.toml").read_text() == "files"
    (destination / "unrelated").mkdir()
    (destination / "unrelated/keep").write_text("preserve")
    assert (destination / "yuos-editor/removed.rs").is_file()
    (native / "removed.rs").unlink()
    (native / "Cargo.toml").write_text("second")
    publish()
    assert sources.prepare_native() == destination
    assert (destination / "yuos-editor/Cargo.toml").read_text() == "second"
    assert not (destination / "yuos-editor/removed.rs").exists()
    assert (destination / "unrelated/keep").read_text() == "preserve"
    assert (destination / "revision").read_text().strip() == lock["revision"]
    assert json.loads((destination / "source-lock.json").read_text()) == lock
    cached = sources.prepare_sources(lock)
    (cached / "products/editor/native/Cargo.toml").write_text("tampered")
    with pytest.raises(RuntimeError, match="modified"):
        sources.prepare_native()


def test_native_manual_image_and_asset_build_paths_agree():
    script = (ROOT / "rootfs/features/desktop/install.sh").read_text()
    assert "scripts/app_sources.py" not in script
    assert "desktop/hyprland-yuos/stage-desktop.sh" in script
    assert '"$APP_PACKAGE_INPUTS"/archives/*.deb' in script


@pytest.mark.parametrize("components", [
    {"../escape": "native"},
    {"valid": "../escape"},
    {"valid": 123},
    ["not-a-map"],
])
def test_invalid_native_exports_are_rejected_before_replacement(tmp_path, monkeypatch, components):
    source = tmp_path / "source"
    product = source / "products/clipboard"
    product.mkdir(parents=True)
    (product / "package.json").write_text(json.dumps({"native": components}))
    monkeypatch.setattr(sources, "ROOT", tmp_path)
    monkeypatch.setattr(sources, "read_lock", lambda: {"products": ["clipboard"]})
    monkeypatch.setattr(sources, "prepare_sources", lambda _: source)
    with pytest.raises(ValueError, match="native|Native"):
        sources.prepare_native()
    assert not (tmp_path / "build/native-apps").exists()


def test_duplicate_native_exports_are_rejected(tmp_path, monkeypatch):
    for product in ("calendar", "clipboard"):
        root = tmp_path / "products" / product
        root.mkdir(parents=True)
        (root / "package.json").write_text('{"native":{"duplicate":"native"}}')
    monkeypatch.setattr(sources, "read_lock", lambda: {"products": ["calendar", "clipboard"]})
    monkeypatch.setattr(sources, "prepare_sources", lambda _: tmp_path)
    with pytest.raises(ValueError, match="duplicate"):
        sources.prepare_native()


def test_media_player_is_package_only_for_hot_swap(tmp_path):
    result = subprocess.run(
        ["bash", str(ROOT / "scripts/hot-swap-to-vmware.sh"), "--no-build", "yuos-player"],
        env={**os.environ, "QCOW": str(tmp_path / "must-not-be-opened.qcow2")},
        capture_output=True, text=True,
    )
    assert result.returncode != 0
    assert "Media Player requires its signed manifest and matching yuos-core/yuos-desktop packages" in result.stderr
    assert "qcow2 missing" not in result.stderr


def test_notifications_is_package_only_for_hot_swap(tmp_path):
    result = subprocess.run(
        ["bash", str(ROOT / "scripts/hot-swap-to-vmware.sh"), "--no-build", "yuos-notifications"],
        env={**os.environ, "QCOW": str(tmp_path / "must-not-be-opened.qcow2")},
        capture_output=True, text=True,
    )
    assert result.returncode != 0
    assert "Notifications requires its signed manifest and matching yuos-core/yuos-desktop packages" in result.stderr
    assert "qcow2 missing" not in result.stderr


def test_native_notifications_keep_private_inputs_and_legacy_state_separate(published_source, tmp_path):
    lock = sources.read_lock()
    assert lock["apps"].count("yuos-notifications") == 1
    assert "notifications" in lock["products"]
    assert not (ROOT / "desktop/notifications").exists()
    assert not (ROOT / "apps/yuos-notifications").exists()
    assert not (ROOT / "apps/notify").exists()
    assert lock["apps"].count("yuos-notifications") == 1
    for library in ("cosmic-notifications-config", "cosmic-notifications-util"):
        assert f'yuos-notifications/{library}/Cargo.toml' not in (
            ROOT / "rootfs/features/desktop/install.sh"
        ).read_text()
    product = published_source / "products/notifications"
    package = json.loads((product / "package.json").read_text())
    assert sources.native_libraries(package, product) == {}
    staged = tmp_path / "native"
    output = subprocess.check_output(
        [sys.executable, str(published_source / "tools/stage_native.py"),
         "notifications", "--root", str(staged)],
        text=True, cwd=published_source,
    )
    assert json.loads(output) == ["yuos-notifications"]
    component = product / package["native"]["yuos-notifications"]
    for library in ("cosmic-notifications-config", "cosmic-notifications-util"):
        assert _app_payload(staged / "yuos-notifications" / library) == _app_payload(component / library)


@pytest.mark.parametrize("export", [
    {"component": "other", "path": "public"},
    {"component": "daemon", "path": "../outside"},
    {"component": "daemon", "path": "/private"},
    {"component": [], "path": "public"},
    {"component": "daemon", "path": "public", "authority": True},
])
def test_invalid_public_native_libraries_are_refused_before_replacement(tmp_path, monkeypatch, export):
    product = tmp_path / "source/products/notifications"
    product.mkdir(parents=True)
    (product / "package.json").write_text(json.dumps({
        "native": {"daemon": "native"}, "native_libraries": {"public-library": export},
    }))
    monkeypatch.setattr(sources, "ROOT", tmp_path)
    monkeypatch.setattr(sources, "read_lock", lambda: {"products": ["notifications"]})
    monkeypatch.setattr(sources, "prepare_sources", lambda _: tmp_path / "source")
    with pytest.raises(ValueError, match="native|Native"):
        sources.prepare_native()
    assert not (tmp_path / "build/native-apps").exists()


def test_native_library_paths_and_cargo_identity_are_bound_to_the_product(tmp_path):
    library = tmp_path / "native/public"
    library.mkdir(parents=True)
    (library / "Cargo.toml").write_text('[package]\nname = "public-library"\n')
    package = {
        "native": {"daemon": "native"},
        "native_libraries": {"public-library": {"component": "daemon", "path": "public"}},
    }
    assert sources.native_libraries(package, tmp_path) == {"public-library": "daemon/public"}
    (library / "Cargo.toml").write_text('[package]\nname = "another-library"\n')
    with pytest.raises(ValueError, match="identity"):
        sources.native_libraries(package, tmp_path)


def test_native_player_source_status_and_package_identity_are_consistent():
    lock = sources.read_lock()
    assert "media-player" in lock["products"]
    assert lock["apps"].count("yuos-player") == 1
    assert "yuos-player" in sources.desktop_apps()
    assert not (ROOT / "desktop/player").exists()
    assert not (ROOT / "apps/yuos-player").exists()
    assert "products/media-player" in (ROOT / "desktop/PROVENANCE.md").read_text()
    assert "tools/native_build.py media-player build" in (ROOT / "desktop/README.md").read_text()
