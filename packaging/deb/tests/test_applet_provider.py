"""Desktop packaging rejects a missing or invalid native Applet provider."""

import json
import os
from pathlib import Path
from platform import machine
import shutil
import subprocess

import pytest


ROOT = Path(__file__).resolve().parents[3]
ARCH = {"x86_64": "amd64", "aarch64": "arm64"}[machine()]


def package_attempt(stage):
    import tomllib
    epoch = json.loads((ROOT / "packaging/release-security/policy.json").read_text())["security_epoch"]
    version = tomllib.loads((ROOT / "yuos-sdk/rust/Cargo.toml").read_text())["package"]["version"]
    return subprocess.run(
        ["bash", str(ROOT / "packaging/deb/build-desktop-deb.sh"), str(stage)],
        env={**os.environ, "ARCH": ARCH, "YUOS_PACKAGE_VERSION": f"{epoch}:{version}",
             "YUOS_DESKTOP_RUNTIME_DEPS": "libc6"},
        capture_output=True, text=True, timeout=10,
    )


@pytest.mark.parametrize("kind", ["missing", "script", "nonexecutable", "symlink", "truncated", "wrong-architecture"])
def test_invalid_provider_is_rejected_before_packaging(tmp_path, kind):
    binary = tmp_path / "usr/libexec/yuos-applet-provider"
    binary.parent.mkdir(parents=True)
    if kind not in ("missing", "symlink"):
        binary.write_bytes(b"#!/bin/sh\nexit 0\n")
        binary.chmod(0o755 if kind != "nonexecutable" else 0o644)
    if kind == "symlink":
        binary.symlink_to("/bin/true")
    elif kind == "truncated":
        binary.write_bytes(b"\x7fELF\x02\x01\x01")
    elif kind == "wrong-architecture":
        shutil.copyfile("/bin/true", binary)
        with binary.open("r+b") as output:
            output.seek(18)
            output.write(b"\xb7\x00" if ARCH == "amd64" else b"\x3e\x00")
    result = package_attempt(tmp_path)
    assert result.returncode != 0
    assert "yuos-applet-provider" in result.stderr
    assert not (tmp_path / "DEBIAN").exists()


def test_native_provider_passes_abi_guard_without_bypassing_other_package_requirements(tmp_path):
    binary = tmp_path / "usr/libexec/yuos-applet-provider"
    binary.parent.mkdir(parents=True)
    shutil.copy2(os.environ.get("YUOS_APPLET_TEST_BINARY", "/bin/true"), binary)
    compositor = tmp_path / "usr/libexec/yuos-hyprland/Hyprland"
    compositor.parent.mkdir()
    shutil.copy2("/bin/true", compositor)
    shell = tmp_path / "usr/lib/yuos/system-desktop/bin/yuos-desktop-shell"
    shell.parent.mkdir(parents=True)
    shutil.copy2("/bin/true", shell)
    file_manager = tmp_path / "usr/lib/yuos/bin/yuos-file-manager"
    file_manager.parent.mkdir(parents=True)
    shutil.copy2("/bin/true", file_manager)
    missing_locker = package_attempt(tmp_path)
    assert missing_locker.returncode != 0
    assert "yuos-lockscreen" in missing_locker.stderr
    assert not (tmp_path / "DEBIAN").exists()
    shutil.copy2("/bin/true", compositor.with_name("yuos-lockscreen"))
    result = package_attempt(tmp_path)
    assert result.returncode != 0
    assert "Official App artifacts are required" in result.stderr
    assert "yuos-applet-provider" not in result.stderr
    assert not (tmp_path / "DEBIAN").exists()
