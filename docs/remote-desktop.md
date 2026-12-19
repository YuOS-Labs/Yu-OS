# Remote Desktop

Machines without a usable local display, such as cloud VMs, can show the
Yu OS desktop over RDP. `yuos-desktop` (and `yuos-desktop-ubuntu`) runs
`yuos-remote-desktop.service`. It listens on `127.0.0.1:3389`, so only
connections through an SSH tunnel reach it.

## Connect

Remote sign-in uses the account password. Cloud accounts created with only an
SSH key have none, so set one first: `sudo passwd <user>`.

1. Open the tunnel from your computer:

   ```bash
   ssh -L 13389:127.0.0.1:3389 <user>@<host>
   ```

2. Point an RDP client at `localhost:13389` and enter the account name and
   password:
   - Windows: Remote Desktop Connection (`mstsc`) or Windows App.
   - macOS, iOS and Android: Windows App.
   - Linux: `xfreerdp3 /v:localhost:13389 /u:<user> /sec:tls /dynamic-resolution`.

Local port 13389 avoids the RDP service that Windows may already run on 3389.
The client warns about the self-signed certificate. Compare it with the
fingerprint from `yuos-remote-desktop status` on the host.

## Sessions

Every remote login is a normal Yu OS desktop login, including first-run setup,
on its own virtual display.
Closing the client only disconnects: the desktop keeps running and the next
connection returns to it. Signing out from the desktop ends the login. The
desktop starts at the client's window size and display scale (for example
200% on a high-density screen) and follows later window resizes.

Each account has at most one remote desktop. Restarting the service signs out
all remote users.

## Clipboard

Text and images copied on either side can be pasted on the other. When a
client connects, the desktop takes over the client's clipboard; after that,
every copy on either side replaces the other's clipboard.

## Sound

The desktop's sound plays on the client. While a client plays it, the desktop
has an output device called "Remote Audio", which is the default. Clients that
support Opus (Yu Remote) get compressed audio; others get uncompressed PCM.

## Microphone

Apps on the desktop can record from the client's microphone, which appears as
"Remote Microphone", the default input. The client records only while an app
is recording, so its microphone indicator shows exactly when the desktop
listens.

## Camera

Apps on the desktop can use the client's camera, which appears as "Remote
Camera" (Yu Remote on Windows). The client's camera turns on only while an app
captures. The camera needs the v4l2loopback module, which `yuos-desktop-ubuntu`
installs as `v4l2loopback-dkms`.

## Location

When the client shares its location (Yu Remote on Windows, with location
allowed in Windows' privacy settings), GeoClue reports it on the desktop, so
the time zone, weather and the agent follow where you are rather than where
the machine is. It is written to `/etc/geolocation` while the client is
connected; an existing `/etc/geolocation` of your own is left alone.

## Latency

Only changed pixels are sent, and the client draws the pointer locally. Small
changes such as typing go out losslessly; larger ones such as scrolling or a
new page go out as H.264. Frames never queue: if the network is slower than the
screen, the client gets the newest frame instead of a backlog. On a long link,
enough frames stay in flight for the full frame rate. The remote desktop runs
at 120 Hz without animations, blur or shadows, and the system uses BBR so a
lossy network (VPN, Wi-Fi) does not throttle frames.

H.264 needs a client that supports it. Windows Remote Desktop Connection and
Windows App do. Ubuntu's FreeRDP package is built without H.264, so it falls
back to slower bitmap updates.

## Administration

```bash
yuos-remote-desktop status            # state, listen address, certificate fingerprint
sudo yuos-remote-desktop enable       # listen on 127.0.0.1:3389 (default)
sudo yuos-remote-desktop enable --public   # listen on 0.0.0.0:3389
sudo yuos-remote-desktop disable
journalctl -u yuos-remote-desktop
```

`--public` lets anyone who can reach port 3389 try to sign in. On cloud VMs,
keep 3389 closed in the network firewall and use the SSH tunnel instead.

Design and code: [`crates/yuos-remote-desktop/MODULE.md`](../crates/yuos-remote-desktop/MODULE.md).
