#!/usr/bin/env python3
"""Exercise the stamped SDK tutorial against unpublished release candidates."""

import argparse
from contextlib import contextmanager
from dataclasses import dataclass
from email.parser import BytesParser
import hashlib
from html.parser import HTMLParser
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory
from threading import Thread
import tomllib
import zipfile


SDK = Path(__file__).resolve().parents[2] / "yuos-sdk"
REPO = "https://github.com/YuOS-Labs/Yu-OS"
GO_MODULE = "github.com/YuOS-Labs/Yu-OS/yuos-sdk/go"
SOURCES = {"python": "main.py", "node": "index.ts", "go": "main.go", "rust": "src/main.rs"}
NODE_TOOLS = "npm install --save-dev typescript@5 @types/node@18"
NODE_BUILD = "npx tsc --strict --skipLibCheck --target ES2022 --module commonjs index.ts"
NODE_CI = "npm ci --omit=dev --no-bin-links"
PROMPT = "Yu OS lets Apps call the user's configured model."
MODEL = "quickstart-local"


def require(condition, message):
    if not condition:
        raise ValueError(message)


def read(path):
    return path.read_text(encoding="utf-8")


@dataclass(frozen=True)
class Release:
    version: str
    python: str

    @property
    def semver(self):
        return self.version.replace(".dev", "-dev.")

    @property
    def tag(self):
        return f"yuos-sdk-v{self.version}"

    @property
    def wheel(self):
        return f"yuos_sdk-{self.version}-py3-none-any.whl"

    @property
    def tgz(self):
        return f"yuos-sdk-node-{self.version}.tgz"


def project_release():
    project = tomllib.loads(read(SDK / "python/pyproject.toml"))["project"]
    release = Release(project["version"], project["requires-python"])
    require(re.fullmatch(r"\d+\.\d+\.\d+\.dev\d{10,}", release.version), "python: invalid SDK version")
    require(re.fullmatch(r">=\d+\.\d+", release.python), "python: expected a minimum version")
    node = json.loads(read(SDK / "node/package.json"))
    rust = tomllib.loads(read(SDK / "rust/Cargo.toml"))["package"]
    require(node["version"] == release.semver, "node: package.json version mismatch")
    require(rust["version"] == release.semver, "rust: Cargo.toml version mismatch")
    require(read(SDK / "go/go.mod").splitlines()[0] == f"module {GO_MODULE}", "go: module mismatch")
    return release


def check_archives(dist, release):
    with zipfile.ZipFile(dist / release.wheel) as wheel:
        metadata = wheel.read(f"yuos_sdk-{release.version}.dist-info/METADATA")
        info = BytesParser().parsebytes(metadata)
        require(info["Name"] == "yuos-sdk" and info["Version"] == release.version,
                "python: wrong wheel name or version")
        require(info["Requires-Python"] == release.python, "python: wrong wheel Requires-Python")
    with tarfile.open(dist / release.tgz, "r:gz") as tgz:
        package = json.load(tgz.extractfile("package/package.json"))
        require(package["name"] == "@yuos/sdk" and package["version"] == release.semver,
                "node: wrong tarball name or version")
        require(package["dependencies"] == json.loads(read(SDK / "node/package.json"))["dependencies"],
                "node: wrong tarball dependencies")


class Tutorial(HTMLParser):
    """Keep the section, language pane and literal code text for each example."""

    def __init__(self):
        super().__init__()
        self.panes = [None]
        self.section = self.example = self.code = None
        self.blocks = {}
        self.links = []
        self.versions = []
        self.in_version = False

    def handle_starttag(self, tag, attrs):
        attr = dict(attrs)
        if "data-example" in attr:
            require(tag == "pre" and len(attr) == len(attrs), f"{attr['data-example']}: invalid example tag")
        if tag == "div":
            self.panes.append(attr.get("data-lang", self.panes[-1]))
        elif tag in ("h2", "h3"):
            self.section = attr.get("id")
        elif tag == "a":
            self.links.append(attr.get("href"))
        elif tag == "span" and attr.get("class") == "sdk-version":
            self.in_version = True
        elif tag == "pre":
            name = attr.get("data-example")
            require(name and self.example is None, f"{self.section}: missing data-example or nested pre")
            require(name not in self.blocks, f"{name}: duplicate block")
            self.example = name
            self.parts = []
            self.syntax = None
        elif tag == "code" and self.example:
            require(self.syntax is None, f"{self.example}: multiple code elements")
            self.syntax = attr.get("class")
            self.code = True

    def handle_data(self, data):
        if self.code:
            self.parts.append(data)
        if self.in_version:
            self.versions.append(data)

    def handle_endtag(self, tag):
        if tag == "div":
            self.panes.pop()
        elif tag == "span":
            self.in_version = False
        elif tag == "code":
            self.code = False
        elif tag == "pre":
            require(self.example and not self.code and self.parts, f"{self.example}: malformed block")
            self.blocks[self.example] = (self.section, self.panes[-1], self.syntax, "".join(self.parts))
            self.example = None


def check_page(html, release):
    page = Tutorial()
    page.feed(html)
    page.close()
    require(page.versions == [f"v{release.version}"], "install: SDK version mismatch or placeholder")
    require(page.links.count(f"{REPO}/releases/tag/{release.tag}") == 1, "install: SDK release URL mismatch")
    require(f"Requires Python {release.python[2:]}+" in html, "python-install: minimum version mismatch")
    require(not re.search(r"(?i)(?:__|\{\{|\$\{)\s*[\w-]*version", html),
            "install: unresolved version placeholder")
    blocks = {}
    order = list(page.blocks)

    def take(name, section, pane=None, syntax="bash"):
        require(name in page.blocks, f"{name}: missing block")
        *location, body = page.blocks.pop(name)
        require(location == [section, pane, f"language-{syntax}"], f"{name}: wrong section or language {location}")
        require(body.strip(), f"{name}: empty block")
        blocks[name] = body

    for lang in SOURCES:
        take(f"{lang}-init", "install", lang)
        take(f"{lang}-install", "install", lang, "toml" if lang == "rust" else "bash")
        take(f"{lang}-manifest", "manifest", lang, "json")
        take(f"{lang}-source", "code", lang, "typescript" if lang == "node" else lang)
        if lang != "python":
            take(f"{lang}-build", "code", lang)
        take(f"{lang}-pack", "ship", lang)
        take(f"{lang}-check", "check-package", lang)
        take(f"{lang}-submit", "submit-local", lang)
        try:
            manifest = json.loads(blocks[f"{lang}-manifest"])
        except json.JSONDecodeError as error:
            raise ValueError(f"{lang}-manifest: {error}") from error
        runtime = lang if lang in ("python", "node") else "binary"
        require(manifest.get("runtime") == runtime and manifest.get("id") == "hello-ai"
                and manifest.get("version") == "0.1.0", f"{lang}-manifest: wrong runtime or App identity")
        require(manifest.get("entry", "main.py") == entry(lang), f"{lang}-manifest: expected {entry(lang)}")
        require(manifest.get("desktop") == {}, f"{lang}-manifest: explicit desktop required")
        require(manifest.get("permissions") == ["ai"], f"{lang}-manifest: expected ai permission")
        op = manifest.get("operations", {}).get("summarize")
        require(isinstance(op, dict), f"{lang}-manifest: missing summarize operation")
        require("needs" not in op, f"{lang}-manifest: obsolete needs")

    take("dev-setup", "dev")
    take("dev-run", "dev")
    take("store-setup", "submit-store")
    take("store-submit", "submit-store")
    take("scaffold", "scaffold")
    require(not page.blocks and not page.example, f"unexpected blocks: {list(page.blocks)} {page.example}")
    for lang in SOURCES:
        steps = [name for name in blocks if name.startswith(lang + "-")]
        pack_index = steps.index(f"{lang}-pack")
        steps = steps[:pack_index] + ["dev-setup", "dev-run"] + steps[pack_index:]
        require([name for name in order if name in steps] == steps, f"{lang}: wrong tutorial step order")
    try:
        rust = tomllib.loads(blocks["rust-install"])
    except tomllib.TOMLDecodeError as error:
        raise ValueError(f"rust-install: {error}") from error
    require(rust == {"dependencies": {"serde_json": "1", "yuos-sdk": {"git": REPO + ".git", "tag": release.tag}}},
            "rust-install: wrong dependencies or SDK tag")
    require("ChatOpts::default()" in blocks["rust-source"] and "ChatOpts::new()" not in blocks["rust-source"],
            "rust-source: expected ChatOpts::default()")
    check_commands(blocks, release)
    return blocks


def entry(lang):
    return {"python": "main.py", "node": "index.js"}.get(lang, "bin/hello-ai")


def package_files(lang):
    files = ["app.json", entry(lang)]
    if lang == "node":
        files.extend(["package.json", "package-lock.json"])
    return files


def check_commands(blocks, release):
    # Validate shell syntax as text. No pipeline, substitution or store command is evaluated.
    def expect(name, *lines):
        actual = [line.lstrip() for line in blocks[name].splitlines()]
        require(actual == list(lines), f"{name}: unexpected command(s) {actual!r}, expected {lines!r}")

    url = f"{REPO}/releases/download/{release.tag}"
    init = ("mkdir hello-ai", "cd hello-ai")
    expect("python-init", *init, "python3 -m venv .venv", "source .venv/bin/activate")
    expect("python-install", f"python3 -m pip install {url}/{release.wheel}")
    expect("node-init", *init, "npm init -y", "npm pkg set type=commonjs")
    expect("node-install", f"npm install {url}/{release.tgz}", NODE_TOOLS)
    expect("node-build", NODE_BUILD)
    expect("go-init", *init, "go mod init hello-ai")
    expect("go-install", f"go get {GO_MODULE}@v{release.semver}")
    expect("go-build", "CGO_ENABLED=0 GOOS=linux go build -o bin/hello-ai .")
    expect("rust-init", "cargo new --vcs none --edition 2021 hello-ai", "cd hello-ai")
    expect("rust-build", "cargo build --release &&", "mkdir -p bin &&", "cp target/release/hello-ai bin/hello-ai")
    expect("dev-setup", "cd ..", "unset YUOS_SESSION", "export YUOS_DEV_AI_URL=http://localhost:11434/v1",
           "export YUOS_DEV_AI_CHAT_MODEL=your-model")
    pipe = "</dev/null 2>&1 | cat"
    expect("dev-run", "(", "set -o pipefail", f'yu app dev ./hello-ai summarize "{PROMPT}" {pipe} &&',
           f"yu app dev ./hello-ai --gui {pipe}", ")")
    for lang in SOURCES:
        binary = lang in ("go", "rust")
        stage = "dist/hello-ai"
        pack = [f"rm -rf {stage}"]
        if binary:
            pack.extend([f"mkdir -p {stage}/bin", f"cp hello-ai/app.json {stage}/",
                         f"cp hello-ai/bin/hello-ai {stage}/bin/", 'ARCH="$(dpkg --print-architecture)"'])
        else:
            files = " ".join(f"hello-ai/{file}" for file in package_files(lang))
            pack.extend([f"mkdir -p {stage}", f"cp {files} {stage}/"])
        if lang == "node":
            pack.append(f"(cd {stage} && {NODE_CI})")
            pack = [line + " &&" for line in pack]
        arch = '"$ARCH"' if binary else "all"
        expect(f"{lang}-pack", *pack, f"yu app pack ./{stage} --arch {arch}")
        deb = 'yuos-app-hello-ai_0.1.0_${ARCH}.deb' if binary else "yuos-app-hello-ai_0.1.0_all.deb"
        quoted = f'"{deb}"' if binary else deb
        check = [f"file {stage}/bin/hello-ai"] if binary else []
        expect(f"{lang}-check", *check, f"dpkg-deb -f {quoted} Architecture", f"dpkg-deb -c {quoted}")
        source = f'"./{deb}"' if binary else f"./{deb}"
        expect(f"{lang}-submit", f"yu app submit {source} --dir ./store-test")
    expect("store-setup", 'git config --global user.name "Your Name"',
           'git config --global user.email "you@example.com"', "gh auth login")
    expect("store-submit", "yu app submit ./yuos-app-<id>_<version>_<arch>.deb")
    expect("scaffold", "yu app create my-app --kind both", "yu app dev ./my-app greet Ada",
           "yu app dev ./my-app --gui")


@contextmanager
def local_server(tarball):
    """Serve the candidate at a stable URL even after copying the npm lockfile."""
    requests = []

    class Handler(BaseHTTPRequestHandler):
        def send_bytes(self, mime, body):
            self.send_response(200)
            self.send_header("Content-Type", mime)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_GET(self):
            if self.path != "/" + tarball.name:
                self.send_error(404)
                return
            self.send_bytes("application/octet-stream", tarball.read_bytes())

        def do_POST(self):
            if self.path != "/v1/chat/completions" or self.headers.get("Authorization"):
                self.send_error(400)
                return
            body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            requests.append(body)
            reply = {"role": "assistant", "content": f"Quickstart reply {len(requests)}"}
            self.send_bytes("application/json", json.dumps({"model": MODEL, "choices": [{"message": reply}]}).encode())

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}", requests
        finally:
            server.shutdown()
            thread.join()


def run(cwd, env, *args, timeout=300):
    command = [str(arg) for arg in args]
    print(f"[{cwd}] $ {shlex.join(command)}", flush=True)
    # This gives yu the same non-TTY streams as the documented pipeline.
    result = subprocess.run(command, cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                            encoding="utf-8", timeout=timeout)
    require(result.returncode == 0,
            f"{shlex.join(command)} exited {result.returncode}\n{result.stdout}")
    return result.stdout.strip()


def build(lang, workspace, env, blocks, dist, release, url):
    app = workspace / "hello-ai"
    if lang == "rust":
        run(workspace, env, "cargo", "new", "--vcs", "none", "--edition", "2021", "hello-ai")
        cargo = app / "Cargo.toml"
        deps = tomllib.loads(blocks["rust-install"])["dependencies"]
        with cargo.open("a", encoding="utf-8") as file:
            file.write(f'\nserde_json = "{deps["serde_json"]}"\n')
            file.write('yuos-sdk = { path = ' + json.dumps(str(SDK / "rust"), ensure_ascii=False) + ' }\n')
    else:
        app.mkdir()
    if lang == "python":
        run(app, env, "python3", "-m", "venv", ".venv")
        env["VIRTUAL_ENV"] = str(app / ".venv")
        env["PATH"] = str(app / ".venv/bin") + os.pathsep + env["PATH"]
        run(app, env, "python3", "-m", "pip", "install", "--no-index", dist / release.wheel)
        version, module = run(app, env, "python3", "-c",
                              "import yuos_sdk; print(yuos_sdk.__version__); print(yuos_sdk.__file__)").splitlines()
        require(version == release.version, f"python-install: imported SDK version {version}")
        site = Path(module).parent.parent
        require(site.is_relative_to(app / ".venv"), f"python-install: SDK outside venv: {module}")
        # The CLI wrapper prepends absent SDK paths, including the system copy.
        # Mark both paths present, in wheel-first order, and disable the repo fallback.
        env["YUOS_SDK_PYTHON_DIR"] = str(site)
        env["PYTHONPATH"] = os.pathsep.join([str(site), "/usr/lib/yuos/python"])
    elif lang == "node":
        run(app, env, "npm", "init", "-y")
        run(app, env, "npm", "pkg", "set", "type=commonjs")
        run(app, env, "npm", "install", f"{url}/{release.tgz}")
        run(app, env, *NODE_TOOLS.split())
    elif lang == "go":
        run(app, env, "go", "mod", "init", "hello-ai")
        run(app, env, "go", "mod", "edit", f"-replace={GO_MODULE}={SDK / 'go'}")
        run(app, env, "go", "get", f"{GO_MODULE}@v{release.semver}")

    (app / "app.json").write_text(blocks[f"{lang}-manifest"], encoding="utf-8")
    (app / SOURCES[lang]).write_text(blocks[f"{lang}-source"], encoding="utf-8")
    if lang == "node":
        run(app, env, *NODE_BUILD.split())
    elif lang == "go":
        run(app, dict(env, CGO_ENABLED="0", GOOS="linux"), "go", "build", "-o", entry(lang), ".")
    elif lang == "rust":
        run(app, env, "cargo", "check")
        run(app, env, "cargo", "build", "--release", timeout=900)
        (app / "bin").mkdir()
        shutil.copy(app / "target/release/hello-ai", app / entry(lang))
    check_entry(app, lang)


def check_entry(app, lang):
    path = app / entry(lang)
    require(path.is_file() and not path.is_symlink(), f"{lang}: missing or invalid entry {path}")


def exercise(yu, workspace, env, requests):
    for args, prompt in [(("summarize", PROMPT), PROMPT), (("--gui",), "Desktop mode launched.")]:
        before = len(requests)
        output = run(workspace, env, yu, "app", "dev", "./hello-ai", *args, timeout=60)
        require(len(requests) == before + 1, f"dev {args}: expected one model request")
        body = requests[-1]
        messages = [{"role": "system", "content": "Summarize in one short sentence."},
                    {"role": "user", "content": prompt}]
        require(body.get("model") == MODEL and body.get("messages") == messages,
                f"dev {args}: wrong model or messages: {body!r}")
        reply = f"Quickstart reply {len(requests)}"
        valid = output == reply if args == ("--gui",) else json.loads(output) == {"summary": reply}
        require(valid, f"dev {args}: wrong output {output!r}")
        print(f"{args[0]}: {MODEL} {messages!r} -> {output}")


def check_elf(path, arch):
    with path.open("rb") as file:
        header = file.read(20)
    machine = int.from_bytes(header[18:20], "little")
    require(header.startswith(b"\x7fELF\x02\x01") and machine == {"amd64": 62, "arm64": 183}.get(arch),
            f"{path}: expected {arch} ELF, got machine {machine}")


def check_node_files(app, release):
    modules = app / "node_modules"
    sdk = json.loads(read(modules / "@yuos/sdk/package.json"))
    require(sdk["name"] == "@yuos/sdk" and sdk["version"] == release.semver, "node: wrong packaged SDK")
    packages = json.loads(read(app / "package-lock.json"))["packages"]
    for path, meta in packages.items():
        if meta.get("dev"):
            require(not (app / path).exists(), f"node: development dependency {path}")
        elif path:
            require((app / path / "package.json").is_file(), f"node: missing dependency {path}")
    # npm may retain the empty scope directory after omitting @types/node.
    for name in (".bin", "@types", "typescript", "undici-types"):
        require(not any(p.is_file() for p in (modules / name).rglob("*")), f"node: development files in {name}")


def inventory(root):
    files = set()
    for path in root.rglob("*"):
        require(not path.is_symlink(), f"package: unexpected symlink {path}")
        require(path.name not in ("target", ".venv", "__pycache__", ".bin"), f"package: build files {path}")
        if path.is_file():
            files.add(path.relative_to(root))
    return files


def package(lang, yu, workspace, env, release):
    app = workspace / "hello-ai"
    stage = workspace / "dist/hello-ai"
    stage.mkdir(parents=True)
    for name in package_files(lang):
        (stage / name).parent.mkdir(exist_ok=True)
        shutil.copy(app / name, stage / name)
    if lang == "node":
        run(stage, env, *NODE_CI.split())
    binary = lang in ("go", "rust")
    arch = run(workspace, env, "dpkg", "--print-architecture") if binary else "all"
    if binary:
        require(arch in ("amd64", "arm64"), f"unsupported architecture {arch}")
    deb = f"yuos-app-hello-ai_0.1.0_{arch}.deb"
    result = json.loads(run(workspace, env, yu, "app", "pack", "./dist/hello-ai", "--arch", arch))
    original = (workspace / deb).read_bytes()
    require(result["deb"] == deb and result["architecture"] == arch
            and result["sha256"] == hashlib.sha256(original).hexdigest(), f"pack: wrong result {result}")
    if binary:
        print(run(workspace, env, "file", stage / entry(lang)))
    for field, expected in {"Architecture": arch, "Package": "yuos-app-hello-ai",
                            "Version": "0.1.0", "X-YuOS-App-Ids": "hello-ai"}.items():
        value = run(workspace, env, "dpkg-deb", "-f", deb, field)
        require(value == expected, f"{deb}: wrong {field}: {value!r}")
    print(run(workspace, env, "dpkg-deb", "-c", deb))
    run(workspace, env, "dpkg-deb", "-x", deb, "unpacked")
    root = workspace / "unpacked"
    payload = root / "usr/lib/yuos/apps/hello-ai"
    files = inventory(stage)
    require(inventory(root) == {payload.relative_to(root) / file for file in files},
            f"{deb}: unexpected or missing packaged files")
    check_entry(payload, lang)
    require(os.access(payload / entry(lang), os.X_OK), f"{deb}: entry is not executable")
    for name in package_files(lang):
        require((payload / name).read_bytes() == (app / name).read_bytes(), f"{deb}: changed {name}")
    if binary:
        check_elf(payload / entry(lang), arch)
    if lang == "node":
        check_node_files(payload, release)
        run(payload, env, "node", "-e", 'require("@yuos/sdk")')
    print(f"{deb}: {len(files)} files, entry {entry(lang)}")
    submission = json.loads(run(workspace, env, yu, "app", "submit", f"./{deb}", "--dir", "./store-test"))
    incoming = workspace / "store-test/submissions/incoming" / deb
    require(submission["submitted"] is True and not incoming.is_symlink() and incoming.read_bytes() == original,
            f"submit: incoming file differs from {deb}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--yu", required=True, type=Path, help="absolute path to yu built from this checkout")
    parser.add_argument("--dist", required=True, type=Path, help="candidate wheel and npm tarball directory")
    args = parser.parse_args()
    require(args.yu.is_absolute() and args.yu.is_file(), "--yu must point to an absolute CLI path")
    release = project_release()
    blocks = check_page(read(SDK / "quickstart.html"), release)
    dist = args.dist.resolve()
    check_archives(dist, release)
    for lang in SOURCES:
        print(f"== {lang}: {release.tag} ==", flush=True)
        with TemporaryDirectory(prefix=f"quickstart-{lang}-") as tmp, local_server(dist / release.tgz) as (url, requests):
            root = Path(tmp)
            workspace = root / "workspace"
            workspace.mkdir()
            (root / "home").mkdir()
            env = {
                "PATH": os.environ["PATH"], "HOME": str(root / "home"), "LANG": "C.UTF-8",
                "YUOS_APPS_DIR": str(root / "apps"), "YUOS_DATA_DIR": str(root / "data"),
                "YUOS_DEV_AI_URL": url + "/v1", "YUOS_DEV_AI_CHAT_MODEL": MODEL,
                "RUSTUP_HOME": os.environ.get("RUSTUP_HOME", str(Path.home() / ".rustup")),
                "GOPROXY": "off", "npm_config_audit": "false", "npm_config_fund": "false",
            }
            print(f"{lang}: init, install and build")
            build(lang, workspace, env, blocks, dist, release, url)
            print(f"{lang}: dev")
            exercise(args.yu, workspace, env, requests)
            print(f"{lang}: pack, check and submit locally")
            package(lang, args.yu, workspace, env, release)
            print(f"{lang}: Quickstart passed", flush=True)


if __name__ == "__main__":
    try:
        main()
    except subprocess.TimeoutExpired as error:
        tail = (error.output or b"")[-4096:].decode("utf-8", errors="replace")
        sys.exit(f"Quickstart failed: {error}\n{tail}")
    except (ValueError, OSError, KeyError, tarfile.TarError, zipfile.BadZipFile) as error:
        sys.exit(f"Quickstart failed: {error}")
