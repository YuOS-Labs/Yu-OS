# Opened-File Snapshots

A sandboxed window reads a file its owner selected in the OS file chooser as a
snapshot in memory, not as a host path. `picker.rs` is that filesystem: a private
read-only FUSE mount that the window sees at `/run/yuos/opened-files`. It never
walks a host path and never writes.

The [GUI Host](../../yuosd/gui/MODULE.md) decides everything. It accepts only the
chooser's own result, copies the pinned file in Root and publishes the bytes under
a random name. The mount only checks and serves them:

- every request must come from the window's own process tree and cgroup;
- `open` and `read` also check the Root-held read lease, so revoking it stops
  access at once;
- a snapshot is at most 32 MiB, a window holds at most eight snapshots and
  64 MiB, and all windows together hold at most 256 MiB;
- listing the directory is not supported, and opening a snapshot for writing
  fails with `EROFS`.

Without `/dev/fuse` the window still starts, but opening files does not work.
Closing the window unmounts the filesystem and joins its worker before Root
removes the mount directory; a failure keeps custody and is retried.

`mod.rs` holds the shared path, fingerprint and mount-table checks. The chooser
and its result handling are tested in `core/test/unit/yuosd/gui/file_picker.rs`.
