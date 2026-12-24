# Workspace Crates Module

## Purpose

`crates/` contains focused Rust packages consumed by the core, SDK, browser,
CLI, semantic, and embedding surfaces.

## Responsibilities

- Isolate reusable binaries/libraries from the core dispatcher.
- Maintain explicit Cargo package boundaries.
- Preserve vendored Obscura internals separately from first-party Yu OS crates.

## Key Files

| Path | Role |
| --- | --- |
| `yuos-embed/` | Reusable embedding, extraction, chunking, walking, and storage contracts |
| `yuos-semantic/` | Filesystem semantic daemon, config, service orchestration, and CLI |
| `yuosd-client/` | Unprivileged typed broker discovery, framing, envelopes, deadlines, and errors |
| `yuos-display-control/` | Closed Unix `SOCK_SEQPACKET` display protocol, kernel login/process identities, and cgroup workload descriptors |
| `yuos-display-registry/` | Root-owned display activation registry, GUI runtime sockets, Wayland security-context creator, and cgroup containment |
| `yuos-display-login/` | Native GNU PAM display activation module (`libpam_yuos_display.so`) |
| `yuos-compositor/` | OS-private native compositor enforcement bridge; no Agent or App capability authority |
| `obscura-*/` | Vendored browser-engine internals |
| `../Cargo.toml` | Workspace membership and shared dependencies |

## Dependencies

Core and `yuos-semantic` depend on `yuos-embed`; the primitives crate does not
import daemon or core orchestration. Core depends on crate APIs; focused crates
do not import core orchestration.
`yuos-embed::SemanticStore::get` reads a namespace/key without an embedding call.
`SemanticStore::open_read_only` permits owner inspection without creating a
database, migrating schema or constructing an embedder.
Its model-backed search checks model identity, dimensions and vector integrity
before returning similarity-ranked candidates; raw precomputed-vector queries
retain the caller-managed vector-space contract.

Personal-file indexing uses `yuos-semantic/src/indexer.rs` and the same SQLite
`SemanticStore`, not the historical `StubEmbedder` JSON corpus. The versioned
`yuos-embed::local` pipe delegates fixed CPU embedding inference to `yu`; these
leaf crates do not import core or select a cloud provider. The shared
`yuos-embed::file_source` helpers pin every path component without symlinks.
Callers still supply owner identity and sharing policy.

`yuos-embed::document` takes the text of UTF-8 files, `.docx` and PDFs with a
text layer. PDFs are parsed by `pdftotext` in a bubblewrap sandbox without
network or access to personal files, because their parser is written in C++ and
downloads are indexed without anyone opening them. Core uses the same function
to recheck a search hit.

Each complete file source is replaced atomically after all embeddings exist
and its held/live file identity is unchanged. Chunks end at lines chosen by
their content, so an edit changes only the chunks around it; the others keep
their vectors. Keys bind chunks to a SHA-256
file revision; indexed text remains a snapshot, not live-file evidence.
Scoped search filters namespace/key eligibility before inspecting private
rows, ranking or limits. Workspace readers additionally recheck current tags,
permissions and source bytes at the broker boundary.

The existing daemon watches configured personal directories and reconciles
deleted, excluded and removed-root sources. A changed file is indexed 3 seconds
after its last change. The first sweep and files with more than 64 new chunks
run on a second thread, so they do not hold up the files being edited. That
thread pauses on battery. Protected credentials/OS state cannot be enabled by
removing user exclusion patterns. Effective file chunks are capped at 448
characters for the 2048-token local inference ceiling; status reports the
requested and effective sizes. Missing models, runtime, unsupported sources and
watcher errors are explicit; there is no cloud or fake-vector fallback.

Desktop broker consumers depend on `yuosd-client`; the client contains no
desktop UI or privileged broker implementation.
System-review commands authenticate the connected Unix peer as root before
sending a request. A socket override or an approved-looking JSON response from
an ordinary user process cannot substitute for OS confirmation.
Its typed command inventory must be updated with every desktop-consumed broker
route, including Activity object-state and policy controls; core route additions alone
do not update this independent client.
Keep Obscura changes scoped and preserve upstream licensing/provenance. Add a
new crate only for a coherent reusable responsibility.

## Tests

Each Rust crate stores private-access unit-test bodies under its own
`test/unit/` tree, mirroring `src/`. Public integration tests may still use the
Cargo-standard `tests/` directory.

```bash
cargo test -p <package-name>
```

Use the package's own test suite before a workspace-wide run.
