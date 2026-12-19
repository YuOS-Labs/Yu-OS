# Remote Desktop (RDP)

`yuos-remote-desktop` signs users in to the protected Yu OS desktop over RDP on
machines without a usable local display, such as cloud VMs. A remote login is
an ordinary `yuos-desktop` PAM login on its own logind seat. The display chain,
compositor authority and shell are the same as for a greetd login. The user
guide is [`docs/remote-desktop.md`](../../docs/remote-desktop.md).

## Processes

| Command | Runs as | Role |
| --- | --- | --- |
| `serve` | Root, `yuos-remote-desktop.service` | TLS RDP listener built on IronRDP. Client Info credentials go through PAM `yuos-desktop`; one remote login per account survives disconnects; a reconnect verifies the password again and rebinds. It also passes the client's location to GeoClue |
| `session` | Root, one per login | The greetd equivalent: PAM auth/account/setcred/open_session with `PAM_RHOST` and `XDG_SEAT`, then `yuos-display-session --desktop` and the bridge as the user, plus the session's camera device. Closing the control socket logs the user out |
| `bridge` | The user, inside the session | `wlr-screencopy` into two sealed memfds shared with the daemon, pointer capture, virtual pointer and keyboard, Hyprland IPC for output mode, scale and effects, the session's clipboard and sound, and the client's microphone and camera |
| `status`, `enable [--public]`, `disable` | Administrator | Listen address in `/etc/yuos/remote-desktop.conf` (default `127.0.0.1:3389`) and the unit state |

The bridge is admitted as a Login-origin Wayland client: the compositor accepts
any process of the owning UID in the host PID namespace. No compositor change
is involved.

## Display

`seat.rs` creates a configfs vkms device `yuos-rdp-<uid>` with primary and cursor
planes. `72-yuos-remote-seat.rules` assigns it `ID_SEAT=seat-yuos-rdp-<uid>`.
logind therefore gives the login a VT-less seat, and Hyprland drives it through
its DRM backend with Mesa llvmpipe. With no render node, Mesa's zink probe
crashes clients in the Vulkan device-select layer. The worker and
`yuos-display-host` therefore give remote-seat processes `LIBGL_ALWAYS_SOFTWARE=1`
and `NODEVICE_SELECT=1`.

## Latency

- Codecs: on clients with the graphics pipeline and H.264 (Windows Remote
  Desktop Connection, Windows App, FreeRDP built with H.264), `gfx.rs` sends
  changes up to 256x128 pixels as lossless Planar bitmaps and larger ones as
  H.264 AVC420 (OpenH264, screen-content mode, BT.709 full range). Small
  changes therefore skip the encode and decode. Other clients get bitmap
  updates.
- Damage only: the bridge copies with damage. The daemon converts only damaged
  rectangles into its I420 copy of the screen and sends only pixels that
  changed. The compositor also damages the area under the pointer, which the
  client draws itself, so those frames cost nothing.
- Frames in flight: about a round trip's worth at 60 frames a second (2 to 8,
  from the frame acknowledgements' round-trip time), so a long link still gets
  every frame. Once acknowledgements fall well behind the round trip, frames
  are queueing, and only two wait for acknowledgement.
- No queues: the daemon keeps the latest frame and merged damage. The encoder
  pulls whatever is newest, so a slow client skips frames instead of falling
  behind. With two buffers, one capture always waits for the next damage while
  the daemon holds the latest frame.
- Client-drawn pointer: vkms has a cursor plane, so moving the pointer costs no
  frame. The bridge captures the pointer image through the cursor session of
  `ext-image-copy-capture` and the daemon sends it as an RDP pointer.
- The bridge sets the output to the client size at 120 Hz and turns off
  Hyprland animations, blur and shadows.
- `TCP_NODELAY` is set on every connection. The desktop's sysctl
  (`60-yuos-desktop-responsiveness.conf`) uses BBR and keeps the congestion
  window between frames, which matters over SSH tunnels on long, lossy paths.

## Clipboard

The client's `CLIPRDR` channel ends in the daemon, whose backend relays the
channel's callbacks to the bridge (`clipboard.rs`). The bridge runs IronRDP's
data-control backend (`ironrdp-cliprdr-native`) on a Wayland connection of its
own. Text (`CF_UNICODETEXT`) and images (`CF_DIB`/`CF_DIBV5`, PNG in the
session) go both ways and are rendered only when something pastes. Contents
travel in memfds next to the messages; the daemon reads only regular files of
at most 100 MiB. A connection starts with the client's clipboard, as with
Windows: the session's copies go to the client after the client's first format
list.

## Sound

The daemon offers the client's `RDPSND` channel Opus at 48 kHz stereo
(128 kbit/s, 20 ms frames), then 16-bit PCM at 48 and 44.1 kHz, and takes the
first the client accepts (`sound.rs`). While the channel plays, the bridge runs
`pw-record` with `media.class = Audio/Sink`: its capture stream is the session's
"Remote Audio" output, which WirePlumber makes the default through its
priority. The bridge passes the PCM that apps play into it to the daemon, which
encodes whole frames and sends them as waves; silent frames are skipped, and an
idle output produces no data. The output goes when the client stops playing or
detaches. IronRDP keeps at most four waves queued, so audio never lags behind a
slow link.

## Microphone

The client records only while an app in the session records, as with Windows
(`microphone.rs`). The connection's first `AUDIO_INPUT` channel only finds out
whether the client can record 48 kHz mono PCM. If it can, the bridge runs
`pw-play -v` as the session's "Remote Microphone" (`media.class = Audio/Source`,
priority above the "Remote Audio" monitor, so it is the default input).
`pw-play` reports when an app starts and stops recording from it. On start the
daemon opens an `AUDIO_INPUT` channel of its own and asks the client to record
(20 ms packets); on stop it closes that channel, which ends the recording on
the client. `pw-play` blocks its loop when it has nothing to read, so while an
app records the bridge writes 10 ms every 10 ms: client audio once 30 ms of it
has arrived, silence otherwise, with at most 100 ms waiting. After a recording
the bridge starts `pw-play` afresh, so nothing left of it starts the next one.

## Camera

The client's camera runs only while an app captures, as with Windows
(`camera.rs`). The login worker gives each remote session a v4l2loopback
device, "Remote Camera" (`modprobe v4l2loopback devices=0`, then
`V4L2LOOPBACK_CTL_ADD`), owned by the user and removed at logout; without the
module the session has no camera. The daemon serves the client's
`RDCamera_Device_Enumerator` channel. When the client announces a camera, the
bridge becomes the device's writer: it sets 1280x720 I420 and writes a black
picture, so apps list the device (v4l2loopback's exclusive capabilities). It
subscribes to v4l2loopback's client-usage event. When an app starts capturing,
the daemon opens the camera's own channel (`DeviceServer`, up to 1080p, H.264
allowed, eight pictures requested ahead), and the pictures reach the bridge in
memfds. The bridge decodes them in the user's process (OpenH264, `zune-jpeg`
for MJPEG, or raw YUY2, NV12 and I420) and fits them into the device's picture
with black bars. When the last app stops, the daemon closes the channel and
the client's camera turns off. `yuos-desktop-ubuntu` recommends
`v4l2loopback-dkms`.

## Location

The daemon serves the client's `Microsoft::Windows::RDS::Location` channel
(`location.rs`, `ironrdp-rdpel`) and writes each fix to `/etc/geolocation`,
GeoClue's static source, so GeoClue's clients (time zone, weather, the agent)
get the client's location instead of the machine's. The file starts with a
marker line; the daemon replaces only its own file or none, and removes it
when the channel closes.

## Files

| Path | Role |
| --- | --- |
| `src/server.rs` | Listener, sign-in, per-account sessions, frame link and RDP display/input handlers |
| `src/gfx.rs` | Graphics pipeline: capability check, Planar/H.264 choice, YUV copy and OpenH264 encoder |
| `src/session.rs`, `src/pam.rs` | Root login worker and libpam FFI |
| `src/bridge.rs` | In-session capture, pointer and input |
| `src/clipboard.rs` | Clipboard relay in the daemon and the session's data-control clipboard in the bridge |
| `src/sound.rs` | Audio formats and Opus encoding in the daemon, the "Remote Audio" output in the bridge |
| `src/microphone.rs` | On-demand `AUDIO_INPUT` channels in the daemon, the "Remote Microphone" in the bridge |
| `src/location.rs` | Client location to GeoClue's static source |
| `src/camera.rs` | v4l2loopback device, on-demand camera channels, and the bridge's decoding writer |
| `src/proto.rs` | Daemon/bridge `SOCK_SEQPACKET` messages with `SCM_RIGHTS` buffers |
| `src/seat.rs` | vkms device and logind seat lifetime |
| `src/config.rs`, `src/tls.rs` | Administrator commands and the self-signed identity in `/var/lib/yuos/remote-desktop/` |
| `../../desktop/hyprland-yuos/session/yuos-remote-desktop.service`, `72-yuos-remote-seat.rules`, `yuos-remote-desktop-vkms.conf` | Unit, seat rule and `vkms create_default_dev=0` |

Build with `cargo build --release -p yuos-remote-desktop --locked`; it needs the
GNU PAM development files, `nasm` (OpenH264 assembly) and `cmake` (the bundled
libopus). `yuos-desktop` installs the binary as
`/usr/lib/yuos/bin/yuos-remote-desktop`, with a symlink at
`/usr/local/bin/yuos-remote-desktop`.
