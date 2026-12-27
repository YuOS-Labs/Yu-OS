#!/usr/bin/env python3
"""Build and stage the Desktop Shell's pinned Qt runtime."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import fcntl
import hashlib
import json
import lzma
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile


ROOT = Path(__file__).resolve().parent
LOCK = ROOT / "qt.lock.json"
INSTALL_DIR = Path("usr/share/yuos-desktop-shell")
QT = "https://download.qt.io/official_releases/qt"


def run(*args, cwd=None, capture=False):
    return subprocess.run(
        args, cwd=cwd, check=True, text=True, capture_output=capture,
    ).stdout


def fetch(directory, url, filename, expected):
    path = directory / filename
    with tempfile.TemporaryDirectory(dir=directory) as incoming:
        candidate = Path(incoming) / filename
        if not path.is_file():
            run("curl", "--proto", "=https", "--proto-redir", "=https", "--fail",
                "--location", "--silent", "--show-error", "--retry", "3",
                "--output", candidate, url)
        else:
            candidate = path
        with candidate.open("rb") as stream:
            if hashlib.file_digest(stream, "sha256").hexdigest() != expected:
                raise ValueError(f"Incorrect pinned Qt source digest: {filename}")
        if candidate != path:
            candidate.rename(path)
    return path


def build(cache, jobs):
    lock = json.loads(LOCK.read_bytes())
    version = lock["version"]
    line = version.rsplit(".", 1)[0]
    release = f"{QT}/{line}"
    options = [
        "-DCMAKE_BUILD_TYPE=Release", "-DCMAKE_INSTALL_LIBDIR=lib",
        "-DQT_BUILD_TESTS=OFF", "-DQT_BUILD_EXAMPLES=OFF",
    ]
    base_options = [
        "-release", "-shared", "-opensource", "-confirm-license",
        "-nomake", "examples", "-nomake", "tests",
        "-no-xcb", "-no-eglfs", "-no-linuxfb", "-no-feature-vnc",
        "-opengl", "desktop", "-sql-sqlite", "-system-sqlite",
    ]
    module_options = {
        "qtmultimedia": ["-DFEATURE_ffmpeg=OFF", "-DFEATURE_gstreamer=ON"],
        "qtimageformats": ["-DFEATURE_system_webp=ON", "-DINPUT_tiff=no"],
    }
    configuration = json.dumps([base_options, options, module_options]).encode()
    digest = hashlib.sha256(LOCK.read_bytes() + configuration).hexdigest()[:16]
    work = (cache / f"qt-{version}-{digest}").resolve()
    for stale in cache.glob("qt-*"):
        if stale.resolve() != work:
            shutil.rmtree(stale)
    downloads = cache / "downloads"
    downloads.mkdir(parents=True, exist_ok=True)
    (work / "src").mkdir(parents=True, exist_ok=True)
    prefix = work / "prefix"
    pending_modules = [
        (module, expected)
        for module, expected in lock["modules"].items()
        if not (work / "build" / module / "installed").is_file()
    ]
    if pending_modules:
        fetch_tasks = [
            (module, f"{release}/{version}/submodules/{module}-everywhere-src-{version}.tar.xz",
             f"{module}-everywhere-src-{version}.tar.xz", expected)
            for module, expected in pending_modules
        ]
        need_qtbase = any(m == "qtbase" and not (work / "src/qtbase").is_dir() for m, _ in pending_modules)
        patch_tasks = [
            (patch, f"{release}/{patch}", patch, sha)
            for patch, sha in (lock["qtbase_corrections"].items() if need_qtbase else ())
        ]
        with ThreadPoolExecutor(max_workers=min(8, len(fetch_tasks) + len(patch_tasks))) as pool:
            mod_futures = {
                module: pool.submit(fetch, downloads, url, fname, expected)
                for module, url, fname, expected in fetch_tasks
            }
            patch_futures = {
                patch: pool.submit(fetch, downloads, url, fname, sha)
                for patch, url, fname, sha in patch_tasks
            }
            archives = {module: fut.result() for module, fut in mod_futures.items()}
            patches = {patch: fut.result() for patch, fut in patch_futures.items()}

        def unpack_module(module):
            source = work / "src" / module
            if source.is_dir():
                return
            with tempfile.TemporaryDirectory(dir=work.parent) as incoming:
                run("tar", "-xf", archives[module], "-C", incoming, "--strip-components=1",
                    "--no-same-owner")
                if module == "qtbase":
                    for patch in lock["qtbase_corrections"]:
                        # The advisory also patches upstream tests whose fixtures
                        # postdate this archive. Apply every non-test hunk strictly.
                        run("git", "apply", "--exclude=tests/**", patches[patch], cwd=incoming)
                # The build tree persists after an interrupted compile, not a partial source extraction.
                Path(incoming).rename(source)

        with ThreadPoolExecutor(max_workers=min(os.cpu_count() or 4, len(pending_modules))) as pool:
            for fut in [pool.submit(unpack_module, module) for module, _ in pending_modules]:
                fut.result()

    for module in lock["modules"]:
        source = work / "src" / module
        output = work / "build" / module
        complete = output / "installed"
        if complete.is_file():
            continue
        output.mkdir(parents=True, exist_ok=True)
        if module == "qtbase":
            run(source / "configure", "-prefix", prefix, *base_options,
                "--", "-G", "Ninja", *options, cwd=output)
        else:
            run(prefix / "bin/qt-configure-module", source, "--", "-G", "Ninja",
                *options, *module_options.get(module, ()), cwd=output)
        run("cmake", "--build", output, "--parallel", str(jobs))
        run("cmake", "--install", output)
        # The installed prefix is self-contained; keep only the completion marker.
        shutil.rmtree(output)
        output.mkdir()
        complete.touch()
    shutil.rmtree(downloads, ignore_errors=True)
    (prefix / "yuos-qt-source").write_text(str(work / "src") + "\n")
    return prefix


def strip(path):
    """Strip an ELF file but keep its function names, compressed as MiniDebugInfo.

    systemd-coredump reads them, so a crash record says where the Shell failed.
    """
    def symbols(*options):
        listing = run("nm", "--format=posix", "--defined-only", *options, path, capture=True)
        return re.findall(r"^(\S+) ([A-Za-z]) ", listing, re.MULTILINE)

    exported = {name for name, _ in symbols("--dynamic")}
    functions = {name for name, kind in symbols() if kind in "Tt"} - exported
    with tempfile.TemporaryDirectory() as work:
        keep, debug, names, section = (Path(work) / name for name in ("keep", "debug", "names", "section"))
        if functions:
            keep.write_text("\n".join(sorted(functions)) + "\n")
            run("objcopy", "--only-keep-debug", path, debug)
            run("objcopy", "--strip-all", f"--keep-symbols={keep}", debug, names)
            section.write_bytes(lzma.compress(names.read_bytes()))
        run("strip", "--strip-unneeded", path)
        if functions:
            run("objcopy", f"--add-section=.gnu_debugdata={section}", path)


def stage(prefix, destination):
    lock = json.loads(LOCK.read_bytes())
    base = destination / INSTALL_DIR
    qt = base / "qt"
    (qt / "lib").mkdir(parents=True)
    for library in sorted((prefix / "lib").glob("libQt6*.so." + lock["version"])):
        if library.name.startswith(("libQt6Test.so.", "libQt6QuickTest.so.",
                                    "libQt6QuickTestUtilsPrivate.so.")):
            continue
        names = re.findall(r"\(SONAME\).*\[([^/\]]+)\]", run("readelf", "-d", library, capture=True))
        if len(names) != 1:
            raise ValueError(f"Missing Qt SONAME: {library.name}")
        shutil.copyfile(library, qt / "lib" / names[0])

    build_artifacts = shutil.ignore_patterns(
        "*.a", "*.o", "*.prl", "*.debug", "*.pdb", "objects-*", "CMakeLists.txt",
    )

    def ignore_runtime_copy(directory, names):
        ignored = set(build_artifacts(directory, names))
        if Path(directory) == prefix / "qml":
            ignored.add("QtTest")
        elif Path(directory) == prefix / "qml" / "Qt":
            ignored.add("test")
        return ignored

    for name in ("plugins", "qml"):
        shutil.copytree(prefix / name, qt / name, ignore=ignore_runtime_copy)
    for required in ("lib/libQt6Core.so.6", "plugins/sqldrivers/libqsqlite.so",
                     "plugins/imageformats/libqjpeg.so", "plugins/imageformats/libqwebp.so",
                     "qml/QtQuick/qmldir", "qml/QtQuick/Controls/qmldir"):
        if not (qt / required).is_file():
            raise ValueError(f"Private Qt runtime is incomplete: {required}")
    if not any((qt / "plugins/platforms").glob("libqwayland*.so")):
        raise ValueError("Private Qt runtime does not include a Wayland platform plugin")

    notices = base / "licenses/qt"
    notices.mkdir(parents=True)
    shutil.copyfile(LOCK, notices / LOCK.name)
    source = Path((prefix / "yuos-qt-source").read_text().strip())
    for module in lock["modules"]:
        shutil.copytree(source / module / "LICENSES", notices / module)

    caelestia = base / "qml/Caelestia"
    elf_tasks = []
    for resource in sorted(base.rglob("*")):
        if resource.is_symlink():
            raise ValueError(f"Native stage must contain owned files, not links: {resource}")
        if resource.is_dir():
            resource.chmod(0o755)
            continue
        if not resource.is_file():
            continue
        resource.chmod(0o644)
        with resource.open("rb") as stream:
            if stream.read(4) != b"\x7fELF":
                continue
        search = ["$ORIGIN", f"$ORIGIN/{os.path.relpath(qt / 'lib', resource.parent)}"]
        if resource.is_relative_to(caelestia):
            search.append(f"$ORIGIN/{os.path.relpath(caelestia / 'lib', resource.parent)}")
        elf_tasks.append((resource, ":".join(search)))

    def finalize_elf(item):
        resource, rpath = item
        run("patchelf", "--set-rpath", rpath, resource)
        strip(resource)

    if elf_tasks:
        with ThreadPoolExecutor(max_workers=min(os.cpu_count() or 4, len(elf_tasks))) as pool:
            for fut in [pool.submit(finalize_elf, item) for item in elf_tasks]:
                fut.result()
    binary = destination / "usr/bin/yuos-desktop-shell"
    run("patchelf", "--set-rpath",
        "$ORIGIN/../resources/usr/share/yuos-desktop-shell/qt/lib", binary)
    strip(binary)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    builder = commands.add_parser("build")
    builder.add_argument("cache", type=Path)
    builder.add_argument("jobs", type=int)
    builder.add_argument("--prefix-file", type=Path)
    stager = commands.add_parser("stage")
    stager.add_argument("prefix", type=Path)
    stager.add_argument("destination", type=Path)
    options = parser.parse_args()
    if options.command == "build":
        if options.jobs < 1:
            parser.error("Qt requires a positive job count")
        cache = options.cache.resolve()
        cache.mkdir(parents=True, exist_ok=True)
        with (cache / ".build.lock").open("a") as file:
            fcntl.flock(file, fcntl.LOCK_EX)
            prefix = build(cache, options.jobs)
        if options.prefix_file:
            options.prefix_file.write_text(str(prefix))
        else:
            print(prefix, flush=True)
    else:
        stage(options.prefix, options.destination)


if __name__ == "__main__":
    main()
