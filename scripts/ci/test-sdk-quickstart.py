#!/usr/bin/env python3
"""Offline mutations of the real tutorial. No release artifacts or toolchains needed."""

import json
from pathlib import Path
import re
import runpy
from tempfile import TemporaryDirectory
import unittest


check = runpy.run_path(str(Path(__file__).with_name("check-sdk-quickstart.py")))
release = check["project_release"]()
html = check["read"](check["SDK"] / "quickstart.html")


class QuickstartTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        # A broken baseline must never be reported as a successful negative test.
        cls.blocks = check["check_page"](html, release)

    def reject(self, before, after, reason):
        self.assertIn(before, html)
        changed = html.replace(before, after, 1)
        self.assertNotEqual(changed, html)
        with self.assertRaisesRegex(ValueError, reason):
            check["check_page"](changed, release)

    def test_manifest(self):
        for lang in check["SOURCES"]:
            with self.subTest(lang=lang):
                original = self.blocks[f"{lang}-manifest"]
                prefix = f'<pre data-example="{lang}-manifest"><code class="language-json">'
                app = json.loads(original)
                app["operations"]["summarize"]["needs"] = ["ai"]
                self.reject(prefix + original, prefix + json.dumps(app), f"{lang}-manifest: obsolete needs")
                app = json.loads(original)
                del app["desktop"]
                self.reject(prefix + original, prefix + json.dumps(app), f"{lang}-manifest: explicit desktop")

    def test_missing_node_entry(self):
        self.reject("hello-ai/index.js ", "", "node-pack: unexpected command")
        with TemporaryDirectory() as tmp:
            app = Path(tmp)
            (app / "app.json").write_text(self.blocks["node-manifest"], encoding="utf-8")
            (app / "index.ts").write_text(self.blocks["node-source"], encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "node: missing .*index.js"):
                check["check_entry"](app, "node")

    def test_node_development_files(self):
        project = check["SDK"] / "node"
        lock = check["read"](project / "package-lock.json")
        with TemporaryDirectory() as tmp:
            app = Path(tmp)
            (app / "package-lock.json").write_text(lock, encoding="utf-8")
            modules = app / "node_modules"
            sdk = modules / "@yuos/sdk"
            sdk.mkdir(parents=True)
            (sdk / "package.json").write_bytes((project / "package.json").read_bytes())
            for path, meta in json.loads(lock)["packages"].items():
                if path and not meta.get("dev"):
                    (app / path).mkdir(parents=True)
                    (app / path / "package.json").write_text(json.dumps(meta), encoding="utf-8")
            scope = modules / "@types"
            scope.mkdir()
            check["check_node_files"](app, release)
            (scope / "index.d.ts").touch()
            with self.assertRaisesRegex(ValueError, "development files in @types"):
                check["check_node_files"](app, release)

    def test_rust_api(self):
        self.reject("ChatOpts::default()", "ChatOpts::new()", "rust-source: expected ChatOpts")

    def test_architecture(self):
        self.reject('--arch "$ARCH"', "--arch all", "go-pack: unexpected command")
        with TemporaryDirectory() as tmp:
            binary = Path(tmp) / "hello-ai"
            for arch, machine, wrong in [("amd64", 62, "arm64"), ("arm64", 183, "amd64")]:
                binary.write_bytes(b"\x7fELF\x02\x01" + bytes(12) + machine.to_bytes(2, "little"))
                check["check_elf"](binary, arch)
                with self.assertRaisesRegex(ValueError, f"expected {wrong} ELF"):
                    check["check_elf"](binary, wrong)

    def test_block_identity(self):
        block = re.search(r'<pre data-example="go-build">.*?</pre>', html, re.S).group()
        self.reject(block, "", "go-build: missing block")
        self.reject(block, block + block, "go-build: duplicate block")
        self.reject('data-lang="python"', 'data-lang="go"', "python-init: wrong section or language")
        self.reject("language-typescript", "language-python", "node-source: wrong section or language")

    def test_release(self):
        self.reject(f"/releases/tag/{release.tag}", "/releases/latest", "install: SDK release URL mismatch")
        self.reject("your-model", "__SDK_VERSION__", "unresolved version placeholder")
        self.reject(f"v{release.version}</span>", "__SDK_VERSION__</span>", "install: SDK version")
        self.reject(release.wheel, "wrong.whl", "python-install: unexpected command")
        self.reject(release.tgz, "wrong.tgz", "node-install: unexpected command")
        self.reject(f"@v{release.semver}", "@v0.0.0", "go-install: unexpected command")
        self.reject(f'tag = "{release.tag}"', 'tag = "main"', "rust-install: wrong dependencies")
        self.reject('serde_json = "1"', "", "rust-install: wrong dependencies")
        self.reject(f"Requires Python {release.python[2:]}+", "Requires Python 3.8+", "python-install: minimum")

    def test_command_failures(self):
        self.reject("set -o pipefail", "set +o pipefail", "dev-run: unexpected command")
        self.reject("cargo build --release &amp;&amp;", "cargo build --release", "rust-build: unexpected command")
        self.reject("--no-bin-links) &amp;&amp;", "--no-bin-links)", "node-pack: unexpected command")
        self.reject("--dir ./store-test", "", "python-submit: unexpected command")


if __name__ == "__main__":
    unittest.main(verbosity=2)
