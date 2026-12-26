"""Exercise package staging in disposable directories without installing a package."""

import json
from pathlib import Path
import shutil
import stat
import subprocess
import tempfile
import unittest

DEB = Path(__file__).resolve().parents[1]
HELPER = DEB / "stage-component.sh"
COMPONENTS = {
    "yuos-core": "core",
    "yuos-base": "base",
    "yuos-desktop": "desktop",
    "yuos-desktop-ubuntu": "desktop",
}
DEST = Path("usr/lib/yuos/system-components.d")


class SystemComponents(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.stage = Path(temp.name) / "stage with spaces"
        self.stage.mkdir()

    def stage_package(self, package, success=True):
        result = subprocess.run(
            ["bash", str(HELPER), str(self.stage), package],
            capture_output=True, text=True, timeout=10,
        )
        self.assertEqual(result.returncode == 0, success, result.stderr)
        if not success:
            return
        dest = self.stage / DEST
        file = dest / (package + ".json")
        self.assertEqual(list(dest.iterdir()), [file])
        self.assertTrue(stat.S_ISREG(file.lstat().st_mode))
        self.assertEqual(stat.S_IMODE(file.stat().st_mode), 0o644)
        doc = json.loads(file.read_text(encoding="utf-8"))
        self.assertIs(type(doc["schema"]), int)
        self.assertEqual(doc, {"schema": 1, "component": COMPONENTS[package], "package": package})
        return file.read_bytes()

    def test_per_package(self):
        for package in COMPONENTS:
            with self.subTest(package=package):
                control = (DEB / package / "control").read_text(encoding="utf-8")
                self.assertIn("Package: " + package, control.splitlines())
                first = self.stage_package(package)
                self.assertEqual(first, self.stage_package(package))
                shutil.rmtree(self.stage / DEST)

    def test_ubuntu_copy(self):
        self.stage_package("yuos-desktop")
        source = self.stage
        self.stage = source.parent / "ubuntu"
        shutil.copytree(source, self.stage)
        self.stage_package("yuos-desktop-ubuntu")
        self.assertTrue((source / DEST / "yuos-desktop.json").is_file())

    def test_ubuntu_stage_alias_preserves_source(self):
        original = self.stage_package("yuos-desktop")
        alias = self.stage.parent / "ubuntu"
        alias.symlink_to(self.stage, target_is_directory=True)
        # Path would normalize the trailing dot before the helper sees it.
        result = subprocess.run(
            ["bash", str(HELPER), f"{alias}/.", "yuos-desktop-ubuntu"],
            capture_output=True, text=True, timeout=10,
        )
        self.assertNotEqual(result.returncode, 0)
        source = self.stage / DEST / "yuos-desktop.json"
        self.assertEqual(list(source.parent.iterdir()), [source])
        self.assertEqual(source.read_bytes(), original)

    def test_unreadable_directory_does_not_gain_another_manifest(self):
        original = self.stage_package("yuos-desktop")
        dest = self.stage / DEST
        marker = dest / ".unknown"
        marker.write_bytes(b"keep")
        dest.chmod(0o300)
        try:
            try:
                list(dest.iterdir())
            except PermissionError:
                self.stage_package("yuos-desktop-ubuntu", success=False)
            else:
                self.skipTest("directory permissions do not prevent enumeration")
        finally:
            dest.chmod(0o755)
        source = dest / "yuos-desktop.json"
        self.assertEqual(set(dest.iterdir()), {source, marker})
        self.assertEqual(source.read_bytes(), original)
        self.assertEqual(marker.read_bytes(), b"keep")

    def test_unknown_package(self):
        for package in ("helium-bin", "yuos-desktop-tools", "../other", ""):
            self.stage_package(package, success=False)
        self.assertEqual(list(self.stage.iterdir()), [])

    def test_build_paths(self):
        for builder, packages in (
            ("build-debs.sh", ("yuos-core", "yuos-base")),
            ("build-desktop-deb.sh", ("yuos-desktop",)),
            ("build-desktop-ubuntu-deb.sh", ("yuos-desktop-ubuntu",)),
        ):
            subprocess.run(["bash", "-n", str(DEB / builder)], check=True)
            lines = (DEB / builder).read_text(encoding="utf-8").splitlines()
            calls = [line.strip() for line in lines if "stage-component.sh" in line
                     and not line.lstrip().startswith("#")]
            self.assertEqual(len(calls), len(packages), builder)
            for package in packages:
                self.assertTrue(any(line.endswith(" " + package) for line in calls), package)


if __name__ == "__main__":
    unittest.main()
