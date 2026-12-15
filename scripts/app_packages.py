"""Consume the official signed App APT channel; never stage App source into OS packages."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timedelta, timezone
from email.utils import parsedate_to_datetime
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import pwd
import re
import shutil
import subprocess
import tarfile


ROOT = Path(__file__).resolve().parents[1]
PACKAGE_ROOT_ENV = "YUOS_APP_PACKAGE_ROOT"
APP_NAME = re.compile(r"yuos-(?:app-|apps-|cap-)[a-z0-9][a-z0-9+.-]*\Z")
REAL_OS_PACKAGES = {"yuos-core", "yuos-base", "yuos-desktop"}
RETIRED_DESKTOP = {"yuos-apps-desktop", "yuos-app-desktop-shell"}
CORE_DESKTOP_PACKAGES = {
    "yuos-apps-agent",
    "yuos-app-activity-monitor",
    "yuos-app-browser",
    "yuos-app-capture",
    "yuos-app-files",
    "yuos-app-launcher",
    "yuos-app-notifications",
    "yuos-app-settings",
    "yuos-app-store",
}
DESKTOP_SHELL_ROOT = "usr/lib/yuos/apps/desktop-shell"
SYSTEM_DESKTOP_ROOT = "usr/lib/yuos/system-desktop"
PREINSTALLED_DIR = "usr/lib/yuos/preinstalled-apps"
APP_ENVELOPE = ".provenance.json"


def run(arguments, **kwargs):
    environment = {
        key: value for key, value in os.environ.items()
        if key not in {"APT_CONFIG", "GPG_PASSPHRASE"}
        and not key.endswith(("_APT_SIGNING_PRIVATE_KEY", "_APT_SIGNING_PASSPHRASE"))
    }
    return subprocess.run(
        [str(argument) for argument in arguments], env=environment,
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=True, **kwargs,
    )


def settings():
    value = json.loads((ROOT / "packaging/app-packages.json").read_text())
    if value["format"] != "yuos.app-package-consumer/v1" or (
        value["url"] != "https://xiaoyu-work.github.io/yuos-app/"
        or value["suite"] != "trixie" or value["component"] != "main"
        or value["architectures"] != ["amd64", "arm64"]
        or not re.fullmatch(r"[0-9A-F]{40}", value["signing_fingerprint"])
    ):
        raise ValueError("Invalid official App package consumer contract")
    return value


def fields(text):
    result = {}
    current = None
    for line in text.splitlines():
        if line.startswith((" ", "\t")) and current:
            result[current] += "\n" + line
        else:
            name, separator, content = line.partition(":")
            if not separator or name in result or not re.fullmatch(r"[A-Za-z][A-Za-z0-9-]*", name):
                raise ValueError("Invalid Debian metadata")
            current = name
            result[name] = content.strip()
    return result


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def work_root():
    root = Path(os.environ.get(PACKAGE_ROOT_ENV, ROOT / "build/app-packages")).resolve()
    if not root.is_relative_to((ROOT / "build").resolve()):
        raise ValueError("App package inputs must be under the OS build directory")
    return root


def keyring(directory, configuration):
    home = directory / "gnupg"
    home.mkdir(mode=0o700, exist_ok=True)
    key = ROOT / configuration["signing_key"]
    output = run(["gpg", "--no-options", "--batch", "--homedir", home,
                  "--with-colons", "--show-keys", key]).stdout.decode()
    fingerprints = []
    primary = False
    for line in output.splitlines():
        parts = line.split(":")
        if parts[0] == "pub":
            primary = True
        elif parts[0] == "fpr" and primary:
            fingerprints.append(parts[9])
            primary = False
    if fingerprints != [configuration["signing_fingerprint"]]:
        raise ValueError("App archive key fingerprint mismatch")
    destination = directory / "archive-keyring.gpg"
    destination.write_bytes(run(["gpg", "--no-options", "--batch", "--homedir", home,
                                 "--output", "-", "--dearmor", key]).stdout)
    return destination


def apt_options(directory, architecture):
    return [
        "-o", f"Dir::Etc::sourcelist={directory / 'sources.list'}",
        "-o", "Dir::Etc::sourceparts=-", "-o", "Dir::Etc::parts=-",
        "-o", "Dir::Etc::main=-", "-o", f"Dir::State={directory / 'state'}",
        "-o", f"Dir::State::status={directory / 'status'}",
        "-o", f"Dir::Cache={directory / 'cache'}",
        "-o", f"Dir::Log={directory / 'log'}",
        "-o", f"APT::Architecture={architecture}",
        "-o", f"APT::Architectures::={architecture}",
        "-o", f"APT::Sandbox::User={pwd.getpwuid(os.geteuid()).pw_name}",
        "-o", "Acquire::Languages=none", "-o", "Acquire::Check-Valid-Until=true",
        "-o", "Acquire::AllowInsecureRepositories=false",
        "-o", "Acquire::AllowDowngradeToInsecureRepositories=false",
        "-o", "APT::Get::AllowUnauthenticated=false",
    ]


def authenticated_records(directory, architecture, configuration):
    ring = keyring(directory, configuration)
    releases = list((directory / "state/lists").glob("*_InRelease"))
    if len(releases) != 1:
        raise ValueError("Missing unique authenticated App APT release")
    result = run(["gpgv", "--status-fd", "2", "--keyring", ring, "--output", "-", releases[0]])
    signatures = [line.split() for line in result.stderr.decode().splitlines()
                  if line.startswith("[GNUPG:] VALIDSIG ")]
    if len(signatures) != 1 or signatures[0][-1] != configuration["signing_fingerprint"]:
        raise ValueError("Wrong App APT release signer")
    release = fields(result.stdout.decode())
    now = datetime.now(timezone.utc)
    issued = parsedate_to_datetime(release["Date"])
    expires = parsedate_to_datetime(release["Valid-Until"])
    if issued.tzinfo is None or expires.tzinfo is None or (
        issued > now + timedelta(minutes=5) or not issued < expires
        or expires <= now or expires - issued > timedelta(days=14)
    ):
        raise ValueError("App APT release is stale or has unbounded validity")
    if release.get("Suite") != configuration["suite"] or (
        architecture not in release.get("Architectures", "").split()
        or configuration["component"] not in release.get("Components", "").split()
    ):
        raise ValueError("App APT release does not match the selected suite/architecture")
    indexes = {}
    for line in release["SHA256"].strip().splitlines():
        digest, size, name = line.split()
        if name in indexes or not re.fullmatch(r"[0-9a-f]{64}", digest):
            raise ValueError("Invalid signed App APT index inventory")
        indexes[name] = (digest, int(size))
    name = f"{configuration['component']}/binary-{architecture}/Packages"
    candidates = list((directory / "state/lists").glob(f"*_binary-{architecture}_Packages*"))
    if len(candidates) != 1:
        raise ValueError("Missing authenticated App APT package index")
    data = run(["/usr/lib/apt/apt-helper", "cat-file", candidates[0]]).stdout
    if (hashlib.sha256(data).hexdigest(), len(data)) != indexes.get(name):
        raise ValueError("App package index differs from its signed release")
    records = [fields(stanza) for stanza in data.decode().strip().split("\n\n") if stanza]
    return [record for record in records if record["Architecture"] in ("all", architecture)]


def compare(left, operation, right):
    result = subprocess.run(
        ["dpkg", "--compare-versions", left, operation, right],
        stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
    )
    if result.returncode not in (0, 1):
        raise ValueError("Invalid App Debian version")
    return result.returncode == 0


def require_os_version(version):
    minimum = f"1:{settings()['runtime_minimum']}"
    if not compare(version, "ge", minimum):
        raise ValueError(f"Official App delivery requires yuos-core/yuos-desktop >= {minimum}")


def dependencies(record):
    for value in record.get("Depends", "").replace("\n", " ").split(","):
        value = value.strip()
        if not value:
            continue
        match = re.fullmatch(r"([a-z0-9][a-z0-9+.-]*)(?: \((<<|<=|=|>=|>>) ([^\s()]+)\))?", value)
        if match:
            name = match[1]
            if name.startswith("yuos-"):
                if re.search(r"-v[0-9]+\Z", name):
                    raise ValueError(f"App package cannot depend on a retired virtual interface: {name}")
                if APP_NAME.fullmatch(name):
                    yield name, match[2], match[3]
                elif name not in REAL_OS_PACKAGES:
                    raise ValueError(f"App package requires an unsupported Yu OS interface: {name}")
        elif re.search(r"\byuos-", value):
            raise ValueError("App package dependencies require an unambiguous exact owner")


def reject_provides(record):
    for item in record.get("Provides", "").replace("\n", " ").split(","):
        name = item.strip().split()[0] if item.strip() else ""
        if name and not re.fullmatch(r"yuos-app-[a-z0-9-]+-desktop", name):
            raise ValueError("App package cannot provide a virtual or OS/authority ABI")


def app_ids(record):
    return record.get("X-YuOS-App-Ids", "").replace(",", " ").split()


def roots(records, variant, configuration, desktop_ids):
    headless = configuration["headless_set"]
    if variant == "agent":
        return [headless]
    records = list(records)
    by_name = {record["Package"]: record for record in records}
    owners = {app: set() for app in desktop_ids}
    for record in records:
        for app in desktop_ids.intersection(app_ids(record)):
            owners[app].add(record["Package"])
    extras = set()
    for name in configuration.get("desktop_extras", []):
        if name in by_name:
            extras.add(name)
        elif name.removesuffix("-desktop") in by_name:
            extras.add(name.removesuffix("-desktop"))
        else:
            extras.add(name)
    packages = {headless, *extras}
    for app, candidates in sorted(owners.items()):
        if len(candidates) > 1:
            non_split = {c for c in candidates if not c.endswith("-desktop")}
            if len(non_split) == 1:
                candidates = non_split
        if len(candidates) != 1:
            raise ValueError(f"Missing or ambiguous official desktop App owner: {app}")
        packages.update(candidates)
    return sorted(packages)


def desktop_app_ids():
    return set((ROOT / "packaging/deb/yuos-desktop/apps.list").read_text().split())


def newest(records):
    best = records[0]
    for candidate in records[1:]:
        if compare(candidate["Version"], "gt", best["Version"]):
            best = candidate
    return best


def selection(records, variant, configuration):
    available = {}
    identities = {}
    for record in records:
        name = record["Package"]
        if not APP_NAME.fullmatch(name) or re.search(r"-v[0-9]+\Z", name):
            raise ValueError("Non-App package in the App APT channel")
        if name in RETIRED_DESKTOP:
            continue
        identity = (name, record["Version"], record.get("Architecture", "all"))
        if identity in identities:
            if identities[identity] != record:
                raise ValueError("Conflicting immutable App APT package tuple")
            continue
        identities[identity] = record
        available.setdefault(name, []).append(record)
    desktop_ids = desktop_app_ids()
    requested = roots(
        (newest(candidates) for candidates in available.values()),
        variant, configuration, desktop_ids,
    )
    pending = [(name, None, None) for name in requested]
    selected = {}
    constraints = {}
    steps = 0
    while pending:
        steps += 1
        if steps > 4096:
            raise ValueError("App package dependency closure exceeds its bound")
        name, operation, version = pending.pop()
        if name not in available:
            raise ValueError(f"Missing official App package: {name}")
        required = constraints.setdefault(name, set())
        if operation:
            required.add((operation, version))
        matching = [record for record in available[name]
                    if all(compare(record["Version"], op, bound) for op, bound in required)]
        if not matching:
            raise ValueError(f"Unavailable matching App dependency: {name}")
        record = newest(matching)
        if selected.get(name) == record:
            continue
        selected[name] = record
        pending.extend(dependencies(record))
    reachable = set()
    pending = requested.copy()
    while pending:
        name = pending.pop()
        if name in reachable:
            continue
        reachable.add(name)
        pending.extend(dep for dep, _, _ in dependencies(selected[name]))
    selected = {name: record for name, record in selected.items() if name in reachable}
    for record in selected.values():
        reject_provides(record)
        if record["Package"] == configuration["headless_set"]:
            continue
        core_deps = re.findall(
            r"(?:^|,\s*)yuos-core(?:\s*\(>= ([^\s()]+)\))?(?:,|$)",
            record.get("Depends", "").replace("\n", " "),
        )
        if len(core_deps) != 1:
            raise ValueError(f"Official App package lacks the required yuos-core dependency: {record['Package']}")
    expected = set(json.loads((ROOT / "packaging/apps.lock.json").read_text())["apps"])
    owners = {}
    for record in selected.values():
        for app in app_ids(record):
            if app in owners:
                raise ValueError(f"Multiple App package owners: {app}")
            owners[app] = record["Package"]
    if variant == "agent":
        expected_agent = expected - desktop_ids
        if not expected_agent.issubset(owners) or not set(owners).issubset(expected):
            raise ValueError("Official App packages do not cover the retained identity selection")
    elif set(owners) != expected:
        raise ValueError("Official App packages do not cover the retained identity selection")
    return sorted(selected.values(), key=lambda record: record["Package"])


def package_files(path, envelopes=None):
    inventory = set()
    data = run(["dpkg-deb", "--fsys-tarfile", path]).stdout
    with tarfile.open(fileobj=io.BytesIO(data)) as archive:
        for member in archive:
            name = member.name.removeprefix("./").rstrip("/")
            if not name:
                continue
            relative = PurePosixPath(name)
            if relative.is_absolute() or ".." in relative.parts:
                raise ValueError("App package inventory escapes its root")
            if not member.isdir():
                if name in inventory:
                    raise ValueError("Duplicate App package payload path")
                inventory.add(name)
            if envelopes is not None and relative.is_relative_to("usr/lib/yuos/apps") \
                    and relative.name == APP_ENVELOPE:
                if not member.isfile() or not 0 < member.size <= 8 * 1024 * 1024:
                    raise ValueError("Preinstalled App requires a bounded provenance envelope")
                raw = archive.extractfile(member).read()
                body = json.loads(raw)["package"]
                app_path = relative.parent.relative_to("usr/lib/yuos/apps").as_posix()
                if body["kind"] != "app" or body["manifest_path"] != "app.json" or app_path == "." \
                        or any(not re.fullmatch(r"[a-zA-Z0-9._-]+", part) for part in app_path.split("/")):
                    raise ValueError("Invalid preinstalled App provenance path")
                app = body["id"]
                if app in envelopes:
                    raise ValueError(f"Duplicate preinstalled App identity: {app}")
                envelopes[app] = (app_path, hashlib.sha256(raw).hexdigest())
    return inventory


def verify_packages(directory, selected, preinstalled=None):
    def inspect_artifact(record):
        path = directory / "archives" / (record["Package"] + ".deb")
        if not path.is_file() or path.stat().st_size != int(record["Size"]) or sha256(path) != record["SHA256"]:
            raise ValueError(f"Missing or changed official App artifact: {record['Package']}")
        control = fields(run(["dpkg-deb", "-f", path]).stdout.decode().strip())
        reject_provides(control)
        for field in ("Package", "Version", "Architecture", "Depends", "Provides", "X-YuOS-App-Ids"):
            if control.get(field, "").replace("\n", " ") != record.get(field, "").replace("\n", " "):
                raise ValueError(f"App artifact differs from its signed package metadata: {field}")
        envelopes = {} if preinstalled is not None and app_ids(record) else None
        inventory = package_files(path, envelopes)
        if envelopes is not None and (
            set(envelopes) != set(app_ids(record)) or any(
                f"usr/lib/yuos/apps/{app_path}/app.json" not in inventory
                for app_path, _ in envelopes.values()
            )
        ):
            raise ValueError("Preinstalled App provenance differs from the selected Debian identities")
        return record["Package"], inventory, envelopes

    workers = min(os.cpu_count() or 4, len(selected) or 1)
    with ThreadPoolExecutor(max_workers=workers) as pool:
        futures = [pool.submit(inspect_artifact, record) for record in selected]
        inspected = [future.result() for future in futures]
    owners = {}
    for package_name, inventory, envelopes in inspected:
        if envelopes is not None:
            preinstalled.update(envelopes)
        for name in inventory:
            if name in owners:
                raise ValueError(f"Multiple dpkg owners for {name}")
            if any(name == root or name.startswith(root + "/") for root in (
                "usr/lib/yuos/python/yuos_sdk",
                DESKTOP_SHELL_ROOT, SYSTEM_DESKTOP_ROOT, PREINSTALLED_DIR,
            )):
                raise ValueError("App package contains OS-owned SDK/runtime or Desktop Shell")
            owners[name] = package_name
    return owners


def prepare(variant, architecture, directory):
    configuration = settings()
    if architecture not in configuration["architectures"]:
        raise ValueError("Unsupported App package architecture")
    if directory.exists():
        shutil.rmtree(directory)
    directory.mkdir(parents=True)
    ring = keyring(directory, configuration)
    (directory / "status").touch()
    (directory / "archives").mkdir()
    for relative in ("state/lists/partial", "cache/archives/partial", "log"):
        (directory / relative).mkdir(parents=True)
    (directory / "sources.list").write_text(
        f"deb [arch={architecture} signed-by={ring} check-valid-until=yes "
        "allow-insecure=no allow-weak=no allow-downgrade-to-insecure=no by-hash=force] "
        f"{configuration['url']} {configuration['suite']} {configuration['component']}\n"
    )
    run(["apt-get", *apt_options(directory, architecture), "update", "--error-on=any", "-qq"])
    selected = selection(authenticated_records(directory, architecture, configuration), variant, configuration)

    def download_package(record):
        relative = PurePosixPath(record["Filename"])
        if not record["Filename"].startswith("pool/") or ".." in relative.parts or relative.is_absolute():
            raise ValueError("Invalid official App package URL")
        run(["curl", "--proto", "=https", "--proto-redir", "=https", "--fail", "--silent", "--show-error",
             "--location", "--max-filesize", record["Size"], configuration["url"] + relative.as_posix(),
             "--output", directory / "archives" / (record["Package"] + ".deb")])

    with ThreadPoolExecutor(max_workers=min(16, len(selected) or 1)) as pool:
        futures = [pool.submit(download_package, record) for record in selected]
        for future in futures:
            future.result()
    verify_packages(directory, selected)
    (directory / "selection.json").write_text(json.dumps(selected, sort_keys=True, indent=2) + "\n")
    return directory


def check(variant, architecture, directory, stage=None, preinstall_policy=None):
    configuration = settings()
    if not (directory / "selection.json").is_file():
        raise ValueError("Official App artifacts are required; run scripts/app_packages.py prepare first")
    records = authenticated_records(directory, architecture, configuration)
    if variant == "agent":
        selection(records, "desktop", configuration)
    selected = selection(records, variant, configuration)
    if selected != json.loads((directory / "selection.json").read_text()):
        raise ValueError("App package inputs differ from the authenticated release selection")
    preinstalled = {} if preinstall_policy else None
    owners = verify_packages(directory, selected, preinstalled)
    if stage is not None:
        check_stage(stage, owners)
    if preinstalled is not None:
        # Desktop includes the headless closure for installation, but Agent owns that policy.
        ids = desktop_app_ids() if variant == "desktop" else (set(preinstalled) - desktop_app_ids())
        contents = "".join(f"{digest} {path}\n" for path, digest in sorted(preinstalled[app] for app in ids))
        target = stage / PREINSTALLED_DIR / f"{variant}.list"
        if preinstall_policy == "stage":
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(contents.encode("ascii"))
            target.chmod(0o644)
        elif target.read_bytes() != contents.encode("ascii"):
            raise ValueError("OS preinstalled App policy differs from the authenticated package selection")
    return selected


def check_stage(stage, owners):
    for path in stage.rglob("*"):
        name = path.relative_to(stage).as_posix()
        if name not in owners and path.is_dir() and not path.is_symlink():
            continue
        if name in owners or name.startswith("usr/lib/yuos/apps/") or (
            name.startswith("usr/lib/yuos/python/")
            and name.split("/")[4] not in ("yuos_sdk",)
        ):
            raise ValueError(f"OS package still owns an App/support/library payload: {name}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=("prepare", "check", "check-version"))
    parser.add_argument("--variant", choices=("agent", "desktop"))
    parser.add_argument("--architecture", choices=("amd64", "arm64"))
    parser.add_argument("--stage", type=Path)
    parser.add_argument("--version")
    parser.add_argument("--print-depends", action="store_true")
    parser.add_argument("--print-recommends", action="store_true")
    parser.add_argument("--preinstall-policy", choices=("stage", "verify"))
    options = parser.parse_args()
    if options.command == "check-version":
        if not options.version:
            parser.error("--version is required")
        require_os_version(options.version)
        return
    if not options.variant or not options.architecture:
        parser.error("--variant and --architecture are required")
    if (options.print_depends or options.print_recommends) and (
        options.command != "check" or options.variant != "desktop"
    ):
        parser.error("--print-depends/--print-recommends requires check --variant desktop")
    if options.preinstall_policy and (options.command != "check" or options.stage is None):
        parser.error("--preinstall-policy requires check --stage")
    directory = work_root() / f"{options.variant}-{options.architecture}"
    if options.command == "prepare":
        prepare(options.variant, options.architecture, directory)
    else:
        selected = check(options.variant, options.architecture, directory, options.stage,
                         options.preinstall_policy)
        if options.print_depends or options.print_recommends:
            desktop_roots = roots(selected, "desktop", settings(), desktop_app_ids())
            chosen = (
                [pkg for pkg in desktop_roots if pkg in CORE_DESKTOP_PACKAGES]
                if options.print_depends
                else [pkg for pkg in desktop_roots if pkg not in CORE_DESKTOP_PACKAGES]
            )
            print(", ".join(chosen))
            return
    print(directory)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, OSError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"error: official App package consumption failed: {error}")
