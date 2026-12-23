# Phone access through Yu cloud

The Yu app reaches a computer from any network through the yuos-cloud relay.
Requests and notifications are end-to-end encrypted between the phone and the
computer; the relay only sees account, device and routing metadata.
`yu agent serve` is not required. On the same Wi-Fi the phone connects to the
computer directly, with the same encryption.

## Account verification and recovery

New accounts receive a 6-digit email code before they can sign in. Codes expire
after 10 minutes, allow five attempts and can be resent after 60 seconds.
Forgot-password requests return the same response whether or not an account
exists. Resetting a password revokes existing sessions but keeps the account's
computer bindings; existing accounts remain verified.

## Bind a computer

In the desktop Agent, choose **Connect phone** in the left sidebar and generate
a pairing QR code. If this computer is already linked, the same page lets you
authorize another phone.

Without the desktop Agent, run the CLI command:

```bash
yu cloud pair                 # release builds connect to the Yu cloud server
yu cloud pair --name "Studio" --server https://cloud.example.com
```

The desktop Agent uses `--json-events` internally to receive QR and claim
events; without that flag, the CLI continues to display a terminal QR code.

Sign in to the Yu mobile app, open **Computers → Add computer** and scan the
QR. The computer connects to the relay by itself within seconds of the
binding, and again at every boot without anyone signing in: pairing lets the
user linger, so systemd starts `yuos-cloud.service` with the user's services.
The pairing command returns once the phone has completed the encrypted
handshake.
QR codes expire after 10 minutes and work once.

One account can bind any number of computers. Each phone must be authorized on
each computer:

```bash
yu cloud authorize-phone      # QR for another phone of the same account
```

## Inspect and unbind

```bash
yu cloud status               # server, device id, phone fingerprints, service state
yu cloud unpair               # unbind and forget phones
journalctl --user -u yuos-cloud.service
```

Removing the computer in the app has the same effect: the connector receives
401, deletes `~/.local/share/yuos/cloud/` and goes idle.

## Network

The computer needs outbound HTTPS/WebSocket access to the server. The
connector reconnects with exponential backoff up to 30 seconds.

It also listens on TCP 47913 for phones on the local network (private and
link-local IPv4 addresses only). The phone learns the computer's address in the
encrypted handshake, tries it in the background, prefers it while it works and
falls back to the relay otherwise. Nothing else changes: the phone still needs
to be authorized on the computer.

## Files

Files picked in the app are uploaded in chunks to `~/Downloads` (a fresh name
never overwrites a file) and sent to the Agent as links to their paths, so it
can move them where you ask. When you ask the Agent for a file, it replies with
a link to the file's absolute path and the app downloads it. Only visible
files in your home folder can be downloaded; hidden folders and credential
files are refused. Both directions resume after a dropped connection from the
last confirmed offset; the relay never stores file content.

## Approvals

A phone can approve Yu Agent requests without the computer password. It holds a
P-256 key that its hardware uses only after Face ID, a fingerprint or, on a
phone without either, the screen lock passcode. Turning this on shows a dialog
on the computer; the owner compares the code on both screens and confirms once
with the computer password. The computer stores only the public key, under
`/var/lib/yuos/phone-approvals`, where the Agent cannot write.

For each approval, yuosd issues a one-use statement with the exact request,
valid for 60 seconds. The phone checks it against what it shows, then signs it.

| | Biometric | Passcode only |
| --- | --- | --- |
| Deny | yes | yes |
| Allow once | yes | yes |
| Allow for this session | yes | no |

The same signature is needed to allow one request of an external coding agent
(Copilot, Claude Code, Codex, ...) chatted with from the phone.

Permanent grants, administrator requests and App reviews stay on the computer.
`yu cloud remove-approval <id>` or **Connect phone** removes a phone at once;
`yu cloud unpair` removes all of them.

## Notifications

Unread notifications with the `immediate` delivery policy are sealed to each
authorized phone and pushed through APNs. The phone decrypts them locally and
labels them with the computer's name.
