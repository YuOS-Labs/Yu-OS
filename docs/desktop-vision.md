# Agent desktop control

On a signed-in Yu OS desktop, bring the target application window forward
and ask the Agent to read or operate it. Desktop control is a routine System
Agent capability: no per-window approval is needed, and the OS records each
window the Agent binds to in the audit log. This is not Windows-host or
remote-desktop control.
The matching `yuos-core` and `yuos-desktop` packages are required on the signed-in system.

The Agent prefers App tools and the browser's DOM when they are available.
Next it reads the window's accessibility tree. A snapshot lists visible
controls as `role "name" @eN [states]`; the Agent reads, clicks, focuses,
toggles, expands, scrolls to or fills a control by its ref. Root runs the
AT-SPI reader as the window owner, matches the window's process and re-checks
the control's role and name before each action. Refs expire on every new
snapshot. It can also send one key chord such as `ctrl+s` to the bound
window when that window already holds keyboard focus. It can focus any
listed window, as in the window manager.

Desktop vision works for controls that must be located visually. It uses the
conversation's selected vision-capable model, including Copilot models with
image input; no separate vision service or model is required. The image is
sent only on the next model request and cannot fall back to another provider.
The image is not written to a file, transcript, memory, or task stream.
The OS records snapshots, control actions, key chords, observations and
clicks as structured facts, not pixels.

A large window first returns a preview. The Agent can observe a region in
native window pixels to see small controls without downscaling. The click
uses zero-based coordinates in that returned crop. The compositor maps the
pixel center through the actual output scale and checks that the pixels still
match, the window has stayed in focus and the normal pointer hit test still
selects that window. An observation can be used at most once. A dispatched
click is not proof that the intended action succeeded; the Agent observes
again to verify the result.

Each action targets the exact window last observed; if the window changes,
the Agent observes again. Control never reaches the lock screen, global
input, dragging or text typed through synthetic key streams. The OS refuses obscured targets,
protected capture surfaces, stale images and unsupported renderers rather
than moving or clicking somewhere else.
