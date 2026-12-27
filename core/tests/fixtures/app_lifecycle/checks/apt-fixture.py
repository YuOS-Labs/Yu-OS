"""Exercise only the private repository's initial writes, entirely in memory."""

import ast
from email.parser import Parser
from pathlib import Path, PurePosixPath
import re

source = Path("core/test/unit/yuosd/app_store/repository.py")
tree = ast.parse(source.read_text())
init = next(n for n in tree.body if isinstance(n, ast.FunctionDef) and n.name == "repository")
data = {}
directories = set()
checked = False


class MemoryPath(PurePosixPath):
    def mkdir(self, **kwargs):
        assert checked
        directories.add(str(self))

    def write_bytes(self, content):
        assert checked
        data[str(self)] = content

    def write_text(self, text, **kwargs):
        self.write_bytes(text.encode())


def require_private_mounts():
    global checked
    checked = True


class BeforePackageCommands(Exception):
    pass


def run(*args, **kwargs):
    raise BeforePackageCommands


env = dict(__builtins__={"str": str}, Path=MemoryPath, BASE=MemoryPath("/fixture"),
           require_private_mounts=require_private_mounts, run=run)
exec(compile(ast.Module(body=[init], type_ignores=[]), str(source), "exec"), env)
try:
    env["repository"]()
except BeforePackageCommands:
    pass
else:
    raise AssertionError("repository setup did not reach the stub runner")

root = "/var/lib/dpkg/"
assert root + "updates" in directories
assert not any(p.startswith(root + "updates/") for p in data)
for name in ("available", "lock", "lock-frontend"):
    assert data[root + name] == b""
raw = data[root + "status"].decode()
assert raw.strip() and raw.endswith("\n"), "private dpkg status needs a complete record"
assert "\n\n" not in raw.strip()
record = Parser().parsestr(raw)
assert not record.defects
assert re.fullmatch(r"[a-z0-9][a-z0-9+.-]+", record["Package"])
for node in tree.body:
    if isinstance(node, ast.Assign) and getattr(node.targets[0], "id", "") in {
        "BUNDLE", "SUPPORT", "SIDE_EFFECT"
    }:
        assert record["Package"] != ast.literal_eval(node.value)
assert record["Status"] == "install ok installed"
assert record["Architecture"] == "all"
assert record["Version"] and record["Description"] and record["Maintainer"]
assert not any(k in record for k in ("Depends", "Provides", "Conflicts", "Replaces", "Breaks"))
# The no-payload package must pass the integration suite's dpkg --audit check.
for extension in ("list", "md5sums"):
    metadata = f"{root}info/{record['Package']}.{extension}"
    assert data.get(metadata) == b"", f"expected empty control file {metadata}"
print("verified isolated dpkg baseline before any package command")
