"""Validate generated offline inventory data without touching a package manager."""
import json
from pathlib import Path
import re
import subprocess
import sys

generator = Path("core/tests/fixtures/app_lifecycle/inventory.py")


def run(*args, ok=True):
    p = subprocess.run([sys.executable, "-B", str(generator), *map(str, args)],
                       capture_output=True, timeout=15)
    if not ok:
        assert p.returncode and not p.stdout, args
        return
    assert not p.returncode, p.stderr[:500]
    return p.stdout


def check(raw, count, size):
    data = json.loads(raw)
    assert data["schema"] == 1
    packages, apps = data["packages"], data["apps"]
    names = {p["name"] for p in packages}
    assert len(names) == len(packages) == count
    for p in packages:
        assert re.fullmatch(r"[a-z0-9][a-z0-9.+-]+", p["name"])
        assert p["version"] and p["architecture"]
    assert len(apps) == len({a["desktopId"] for a in apps}) == size
    assert len({a["path"] for a in apps}) == size
    for a in apps:
        assert a["owner"] in names and a["name"] and a["exec"] == "/bin/true"
        assert a["desktopId"].endswith(".desktop") and a["path"].endswith("/"+a["desktopId"])
    if size == 200:
        assert len({a["owner"] for a in apps}) < size
        assert any(not a["name"].isascii() for a in apps)


raw = run()
assert raw == run()
check(raw, 2000, 200)
for n, m in [(1, 0), (1, 1), (12, 4), (10000, 2)]:
    check(run("--packages", n, "--apps", m), n, m)
for n, m in [(0, 0), (-1, 0), (2, 3), (2, -1), (10001, 1), ("x", 1)]:
    run("--packages", n, "--apps", m, ok=False)
print("PASS: deterministic offline inventory, dimensions and bounds")
