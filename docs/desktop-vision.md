# Agent desktop control

On a signed-in Yu OS desktop, ask the Agent to read or operate an application
window. The window has to be visible, but it does not need to be in front. Desktop control is a routine System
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

The Agent has its own mouse and never moves yours. It has the shape of your
mouse pointer in the accent colour. It works like yours: it travels across the
screen, the windows it passes and reaches get the same hover, press and release
events, and it stays where it last acted. Every action in the user interface
goes through it: clicks, typing, key chords, controls, web pages in the attached
browser, and focusing, closing, moving or opening windows. App tools, commands
and APIs change nothing on screen, so they show nothing. A second mouse appears
only when two actions overlap in time. The pointer outlines a control when its
position is known and glows while the Agent thinks. You can keep using your
mouse and keyboard in other windows meanwhile. Click a window the Agent is working in, or press Esc
twice, to take over; the Agent then stops and asks you how to proceed.
Typing and key chords still need keyboard focus. If you moved to another
window, the Agent does not take focus back and fills fields by ref instead.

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
match and the normal pointer hit test still selects that window. An observation can be used at most once. A dispatched
click is not proof that the intended action succeeded; the Agent observes
again to verify the result.

Each action targets the exact window last observed; if the window changes,
the Agent observes again. Control never reaches the lock screen, global
input, dragging or text typed through synthetic key streams. The OS refuses obscured targets,
protected capture surfaces, stale images and unsupported renderers rather
than moving or clicking somewhere else.
