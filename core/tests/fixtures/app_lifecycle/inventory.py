"""Print a synthetic software inventory for list performance tests.

The output depends only on the two counts. Nothing is read from the host and
nothing is written except the single JSON document on standard output.
"""
import argparse
import json
import sys

DEFAULT_PACKAGES = 2000
DEFAULT_APPS = 200
MAX_PACKAGES = 10000

# One app name stem per language, used in rotation.
APP_NAMES = (
    "Sample App",
    "示例应用",
    "サンプルアプリ",
    "예제 앱",
    "Application d’exemple",
    "Пример приложения",
    "Beispielprogramm für Tests",
)
ARCHITECTURES = ("amd64", "all")


def package(index):
    return {
        "name": f"yuos-synth-pkg-{index:05d}",
        "version": f"{1 + index % 3}.{index % 10}.{index % 7}-1",
        "architecture": ARCHITECTURES[index % len(ARCHITECTURES)],
    }


def app(index, packages):
    # Apps 3 and 4 share a package, then 7 and 8 share one, and so on. The
    # owner index never exceeds the app index, so it always names a package.
    # Packages after the last owner have no launcher entry.
    owner = packages[index - index // 4]["name"]
    desktop_id = f"org.example.synthetic.app{index:05d}.desktop"
    return {
        "desktopId": desktop_id,
        "name": f"{APP_NAMES[index % len(APP_NAMES)]} {index:05d}",
        "owner": owner,
        "path": f"/usr/share/applications/{desktop_id}",
        "exec": "/bin/true",
    }


def inventory(package_count, app_count):
    packages = [package(index) for index in range(package_count)]
    return {
        "schema": 1,
        "packages": packages,
        "apps": [app(index, packages) for index in range(app_count)],
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument(
        "--packages", type=int, default=DEFAULT_PACKAGES, metavar="N",
        help=f"number of packages, 1 to {MAX_PACKAGES} (default: %(default)s)",
    )
    parser.add_argument(
        "--apps", type=int, default=DEFAULT_APPS, metavar="M",
        help="number of apps, 0 to N (default: %(default)s)",
    )
    args = parser.parse_args()
    if not 1 <= args.packages <= MAX_PACKAGES:
        parser.error(f"--packages must be between 1 and {MAX_PACKAGES}")
    if not 0 <= args.apps <= args.packages:
        parser.error("--apps must be between 0 and the package count")
    json.dump(inventory(args.packages, args.apps), sys.stdout,
              separators=(",", ":"))
    sys.stdout.write("\n")


if __name__ == "__main__":
    main()
