# Desktop shell provenance

These are complete source imports, not submodules or build-cache references.
Source files, native plugins, resources, documentation, build metadata,
licenses and executable modes are retained. The libcava import excludes its
unrelated Android signing keystore; that file is not Linux source or a build
dependency.

| Local source | Upstream | Revision | License |
| --- | --- | --- | --- |
| `native/caelestia/` | <https://github.com/caelestia-dots/shell> | `e72df8eb687246aa6c6ec6daa631073b374e5215` | GPL-3.0 |
| `native/caelestia-cli/` | <https://github.com/caelestia-dots/cli> | `9ab901f592917454da396ea012c50dd2c3f37003` | GPL-3.0 |
| `native/caelestia/plugin/3rdparty/libcava/` | <https://github.com/LukashonakV/cava> | `f03278ef9e5e7948fb206453d2f02758f8db216c` (`1.0.0`) | MIT |
| `native/m3shapes/` | <https://github.com/soramanew/m3shapes> | `32ad9ce328bb77ed349b40a3be10ee9ea610b8ab` | Apache-2.0 |
| `native/quickshell/` | <https://github.com/quickshell-mirror/quickshell> | `9b0f339b19057f4731bf3b48293307d7ef241671` | LGPL-3.0 |
| `native/caelestia/assets/material-symbols/` | <https://github.com/google/material-design-icons> | `10ecc14790612ca8fd164e3f4ffe9c16fc50d5b7` | Apache-2.0 |

`MaterialSymbolsRounded.ttf` is the unmodified
`variablefont/MaterialSymbolsRounded[FILL,GRAD,opsz,wght].ttf` asset
(`sha256:7e74e36533ccee12c2b81e75bfcf3ccf123d3bb7e7e46d65d94445f23db0c97c`).
The Shell ships and loads it with the original license, without a system font
installation.

The shell dependency revisions are selected by Caelestia's imported `flake.lock`.
Its exact Nix package set selects the libcava 1.0.0 fork above.
The original Git tree IDs are recorded in
[`upstream.lock.json`](upstream.lock.json). At import, the three local trees
match those IDs exactly, including file modes. They contain no Git submodules
or Git LFS pointer substitutions.

Existing whitespace in imported upstream files is retained through file-scoped
`.gitattributes` exceptions rather than rewriting the imported source or
license text. Yu OS-owned files retain the normal repository checks.

The complete 590-file Quickshell source is bundled with the Desktop Shell,
not supplied by a shared OS runtime. Its narrow entry adapter consumes
the common Host's GUI selector and selects only the package resource directory;
ordinary upstream CLI mode remains available for source development. The
cpptrace build dependency is pinned to the exact 1.0.4 commit. Rendering and AI
authority are not moved into the engine. Quickshell, Qt and other dependencies
retain their original licenses; `native/LICENSE` preserves the shell's GPL terms.

Subsequent Yu OS modifications remain subject to the applicable source
licenses. Distribution must preserve notices and provide corresponding source
and other required materials; importing the source does not grant trademark
rights or permission to publish a release.

Yu OS modified the Shell presentation on 2026-11-19: the Quiet design replaces
the upstream left bar and integrated launcher. The retained Caelestia code
and its adaptations are distributed under the original GPL-3.0 terms.

The Quiet dock and panel polish took presentation cues from
[Dux Shell](https://github.com/duxlabs-dev/dux-shell/tree/745a805d3dc049cc2d036b791fbac27dd348ef42)
([MIT, copyright 2025 Avenge Media LLC](https://github.com/duxlabs-dev/dux-shell/blob/745a805d3dc049cc2d036b791fbac27dd348ef42/LICENSE)):
fixed hit boxes, icon source sizing independent of hover frames, and
interruptible panel motion. The implementation uses existing Qt Quick and
Caelestia components; no Dux code, artwork or services are bundled.

The springs of the gliding highlight, the reshaping panel and the stacked
notifications start from the constants of
[Motion Brew](https://github.com/easiblu/motion-brew-components/tree/d3c3860c6a5d1c63e2582e9a042778e4be4a9f36)
(MIT, copyright 2026 Md Eftakher). They are written for Qt Quick; no Motion
Brew code is bundled.

The Yu OS CMake adapter builds only libcava's original `cavacore.c` into the
native UI plugin, with FFTW. It does not build the terminal program or its raw
audio-input backends, download a library during configure, or substitute a
different Cava implementation. Retained library files and licenses keep their
original bytes; `excluded_files` records the keystore omission.

The launcher delegates desktop intents to the existing OS service through the
published SDK, rather than executing desktop-entry command strings. Its
superseded direct terminal wrapper is removed. Native component staging is
rebuilt before installation so deleted files cannot survive incremental builds.

No Omarchy source, OS authority implementation, user configuration, credentials
or installed state is included in this import.
