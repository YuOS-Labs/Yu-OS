"""Offline regressions for Yu-OS desktop package metadata and Helium launcher."""

import configparser
import re
import shlex
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
DEB = ROOT / "packaging" / "deb"
SESSION_DIR = ROOT / "desktop" / "hyprland-yuos" / "session"
STAGE_SCRIPT = ROOT / "desktop" / "hyprland-yuos" / "stage-desktop.sh"
HELIUM_DESKTOP = SESSION_DIR / "helium.desktop"
LAUNCHER_SOURCE = SESSION_DIR / "yuos-open-browser"

FIELD_RE = re.compile(r"^([^:\s][^:]*):[ \t]*(.*)$")
DEP_RE = re.compile(
    r"^(?P<name>[A-Za-z0-9_][A-Za-z0-9+._-]*)(?::[a-z0-9-]+)?"
    r"(?:\s*\(\s*(?P<op><<|<=|>=|>>|=|<|>)\s*(?P<version>[^()\s]+)\s*\))?$"
)
INSTALL_MODE_RE = re.compile(r"^-Dm([0-7]{3,4})$")
CONTROL_OPEN_RE = re.compile(r"^(if|for|while|until|case)\b")
CONTROL_CLOSE_RE = re.compile(r"^(fi|done|esac)\b")


def parse_fields(text):
    """Parse the first control stanza, folding continuations and ignoring comment lines."""
    fields, current = {}, None
    for raw in text.splitlines():
        if raw.lstrip().startswith("#"):
            continue
        line = raw.rstrip()
        if not line.strip():
            if fields:
                break
            continue
        if line[0] in " \t":
            if current is None:
                raise ValueError("continuation line outside a field")
            fields[current] += " " + line.strip()
            continue
        match = FIELD_RE.match(line)
        if match is None:
            raise ValueError(f"invalid control line: {raw!r}")
        current = match.group(1).lower()
        if current in fields:
            raise ValueError(f"duplicate control field: {current}")
        fields[current] = match.group(2).strip()
    return fields


def direct_dependencies(text, fields=("depends",)):
    """Return mandatory, non-alternative (name, operator, version) entries."""
    parsed = parse_fields(text)
    entries = []
    for field in fields:
        for group in parsed.get(field, "").split(","):
            group = " ".join(group.split())
            if not group or "|" in group:
                continue
            match = DEP_RE.fullmatch(group)
            if match is None:
                raise ValueError(f"invalid dependency: {group!r}")
            entries.append((match.group("name"), match.group("op"), match.group("version")))
    return entries


def helium_entries(text, fields=("depends",)):
    return [(op, version) for name, op, version in direct_dependencies(text, fields)
            if name == "helium-bin"]


def is_min_constraint(entry):
    return entry[0] == ">=" and bool(entry[1])


def staging_branches(text):
    """Return cached and fresh staging branch lines using the outer if/else/fi."""
    lines = [line for line in text.splitlines() if not line.lstrip().startswith("#")]
    start = next(
        i for i, line in enumerate(lines)
        if line.startswith("if ") and '"$cached_stage"' in line and '"$cached_deps"' in line
    )
    else_at = lines.index("else", start)
    end = len(lines) - 1 - lines[::-1].index("fi")
    return lines[start + 1 : else_at], lines[else_at + 1 : end]


def direct_lines(lines):
    """Yield active non-control lines at the branch's direct execution level."""
    depth = 0
    for line in lines:
        stripped = line.strip()
        if not stripped or stripped.startswith("#"):
            continue
        if CONTROL_CLOSE_RE.match(stripped) or stripped == ")":
            depth -= 1
        elif stripped == "(" or CONTROL_OPEN_RE.match(stripped):
            depth += 1
        elif depth == 0:
            yield stripped


def branch_assignment(lines, name):
    prefix = name + "="
    values = [line[len(prefix) :] for line in direct_lines(lines) if line.startswith(prefix)]
    return values[-1] if values else None


def install_commands(lines):
    """Return (source, destination, mode) for direct-level install commands."""
    commands = []
    for line in direct_lines(lines):
        if not line.startswith("install "):
            continue
        try:
            tokens = shlex.split(line, comments=True, posix=True)
        except ValueError:
            continue
        mode = next((m.group(1) for t in tokens[1:] if (m := INSTALL_MODE_RE.fullmatch(t))), None)
        operands = [t for t in tokens[1:] if not t.startswith("-")]
        if mode is not None and len(operands) >= 2:
            commands.append((operands[-2], operands[-1], mode))
    return commands


class HeliumDesktopTests(unittest.TestCase):
    def test_desktop_dependencies(self):
        for package in ("yuos-desktop", "yuos-desktop-ubuntu"):
            with self.subTest(package=package):
                text = (DEB / package / "control").read_text(encoding="utf-8")
                self.assertEqual(parse_fields(text).get("package"), package)
                helium = helium_entries(text)
                self.assertEqual(len(helium), 1)
                self.assertTrue(is_min_constraint(helium[0]))

    def test_headless_dependencies(self):
        for package in ("yuos-core", "yuos-base"):
            with self.subTest(package=package):
                text = (DEB / package / "control").read_text(encoding="utf-8")
                self.assertEqual(parse_fields(text).get("package"), package)
                self.assertEqual(helium_entries(text, ("depends", "pre-depends")), [])

    def test_custom_launcher(self):
        self.assertTrue(LAUNCHER_SOURCE.is_file())
        parser = configparser.RawConfigParser(
            interpolation=None, strict=True, delimiters=("=",), comment_prefixes=("#",)
        )
        parser.optionxform = str  # preserve key case while reading the desktop entry
        parser.read_string(HELIUM_DESKTOP.read_text(encoding="utf-8"))
        self.assertTrue(parser.has_section("Desktop Entry"))
        entry = parser["Desktop Entry"]
        self.assertEqual(entry.get("Type"), "Application")
        self.assertEqual(entry.get("Exec"), "/usr/local/bin/yuos-open-browser %U")
        cached, fresh = staging_branches(STAGE_SCRIPT.read_text(encoding="utf-8"))
        expected = [
            ("$session/yuos-open-browser", "$stage/usr/local/bin/yuos-open-browser", "0755"),
            ("$session/helium.desktop", "$stage/usr/local/share/applications/helium.desktop", "0644"),
        ]
        sources, targets = {e[0] for e in expected}, {e[1] for e in expected}
        for branch, lines in (("cached", cached), ("fresh", fresh)):
            with self.subTest(branch=branch):
                found = [c for c in install_commands(lines) if c[0] in sources or c[1] in targets]
                self.assertCountEqual(found, expected)
        self.assertEqual(branch_assignment(cached, "session"), '"$project/desktop/hyprland-yuos/session"')
        self.assertEqual(branch_assignment(fresh, "session"), '"$work/hyprland-yuos/session"')
        self.assertEqual(branch_assignment(fresh, "source_adapter"), '"$project/desktop/hyprland-yuos"')
        self.assertIn('cp -a "$project/desktop/hyprland" "$source_adapter" "$work/"', direct_lines(fresh))

    def test_dependency_controls(self):
        cases = {
            "recommends": "Package: demo\nDepends: adduser\nRecommends: helium-bin (>= 1.0)\n",
            "similar names": "Package: demo\nDepends: helium-bin-extra (>= 1.0), libhelium-bin (>= 1.0)\n",
            "alternative first": "Package: demo\nDepends: helium-bin (>= 1.0) | browser\n",
            "alternative second": "Package: demo\nDepends: browser | helium-bin (>= 1.0)\n",
            "missing version": "Package: demo\nDepends: helium-bin\n",
            "comment only": "Package: demo\n# Depends: helium-bin (>= 1.0)\nDepends: adduser\n",
            "inline hash": "Package: demo\nDepends: helium-bin (>= 1.0) # | browser\n",
        }
        for label, text in cases.items():
            with self.subTest(case=label):
                entries = helium_entries(text)
                if label == "missing version":
                    self.assertEqual(entries, [(None, None)])
                    self.assertFalse(is_min_constraint(entries[0]))
                else:
                    self.assertEqual(entries, [])
        with self.assertRaises(ValueError):
            helium_entries("Package: demo\nDepends: helium-bin (>= 1.0) # note\n")
        self.assertEqual(helium_entries("Package: demo\nPre-Depends: helium-bin (>= 1.0)\n",
                                        ("depends", "pre-depends")), [(">=", "1.0")])
        self.assertEqual(helium_entries("Package: demo\nDepends: adduser, helium-bin (>= 9.9)\n"),
                         [(">=", "9.9")])


if __name__ == "__main__":
    unittest.main()
