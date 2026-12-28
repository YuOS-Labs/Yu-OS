# Agent desktop control

On a signed-in Yu OS desktop, ask the Agent to read or operate anything on the
screen: application windows, the top bar, menus, desktop icons and widgets. A
window has to be visible, but it does not need to be in front. Desktop control is a routine System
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
screen, what it passes and reaches gets the same hover, press and release
events, and it stays where it last acted. It clicks with the left, right or
middle button, double-clicks, drags files, text, sliders, title bars and window
edges, and scrolls. A click brings a window up but leaves the keyboard with you. Every action in the user interface
goes through it: clicks, typing, key chords, controls, web pages in the attached
browser, and focusing, closing, moving or opening windows. App tools, commands
and APIs change nothing on screen, so they show nothing. A second mouse appears
only when two actions overlap in time. The pointer outlines a control when its
position is known and glows while the Agent thinks. You can keep using your
mouse and keyboard in other windows meanwhile. Click a window the Agent is working in, or press Esc
twice, to take over; the Agent then stops and asks you how to proceed.
Typing and key chords still need keyboard focus. If you moved to another
window, the Agent does not take focus back and fills fields by ref instead.

When the screen is locked, for example while you ask from your phone, the Agent
works on the same desktop behind the lock screen. The displays show only the lock
screen, or stay off. Clicks and keys at the computer reach only the lock screen
and do not stop the Agent. After you unlock, the windows are as the Agent left
them. The Agent cannot unlock the screen, and it draws nothing for you meanwhile.
It cannot use the desktop while another account has the screen, and a computer
that sleeps does no work.

Desktop vision works for controls that must be located visually. It uses the
conversation's selected model, which has to accept images; no separate vision
service or model is required. The image is sent only on the next model request
and cannot fall back to another provider.
The image is not written to a file, transcript, memory, or task stream.
The OS records snapshots, control actions, key chords, observations and
clicks as structured facts, not pixels.

A picture shows one window or a whole screen, scaled to at most 1280 pixels, and
the Agent can observe a region to read small text. It then names zero-based
coordinates in that picture. The compositor maps them through the real output
scale and checks that the picture around the target still matches before the
mouse moves, and that the same window or panel is still below the mouse before
it presses. A picture is good for one action. A dispatched action is not proof
that it succeeded; the Agent observes again to verify the result.

Controls found by ref and elements of web pages are pressed with the same mouse
when the App or page confirms that the mouse is on them. Text is then written
into the field directly instead of key by key. Otherwise the App's own
accessibility action is used.

Permission, password and screen sharing dialogs, the Agent's own window with its
approvals, and the lock screen are for the user only. They are left out of the
pictures, and the compositor refuses presses and keys there. The OS also refuses
protected capture surfaces, stale images and unsupported renderers rather
than moving or clicking somewhere else.
