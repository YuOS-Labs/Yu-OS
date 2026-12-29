# Phone access

The Yu app reaches a computer directly on the same network, without an account,
or from any network through the yuos-cloud relay.
Requests and notifications are end-to-end encrypted between the phone and the
computer; the relay only sees account, device and routing metadata.
`yu agent serve` is not required for either, only for pairing with a server address. A phone bound through the cloud
also connects directly while it is on the same Wi-Fi, with the same encryption.

## Pair on the same network

```bash
yu cloud pair --lan           # no server or account needed
```

Scan the QR code with the Yu app within 5 minutes. It works once, and a new one
replaces it; Ctrl-C cancels it. The phone and computer must be on the same
network, and TCP port 47913 of the computer must be free and reachable. The
command starts `yuos-cloud.service`, which listens on that port. Without systemd,
keep `yu cloud run` running instead.

A phone has one entry on the computer with up to two authorizations: `direct`
from this pairing and `cloud` from the account. The relay requires `cloud`; a
direct connection accepts either. Adding or removing one never changes the other
or the phone's approval registration.

With `--json-events` the command prints one JSON object per line:

| Line | When |
| --- | --- |
| `{"event":"pairing_qr","uri":string,"expires_at":integer}` | the QR code is ready |
| `{"status":"authorized","name":string}` | last line, exit code 0 |
| `{"event":"pairing_ended","reason":"expired"\|"cancelled"\|"replaced"}` | last line, exit code 1 |
| `{"error":string}` | last line for any other failure, exit code 1 |

## Account verification and recovery

New accounts receive a 6-digit email code before they can sign in. Codes expire
after 10 minutes, allow five attempts and can be resent after 60 seconds.
Forgot-password requests return the same response whether or not an account
exists. Resetting a password revokes existing sessions but keeps the account's
computer bindings; existing accounts remain verified.

## Pair with a server address

For a server, a domain or a reverse proxy, or a phone without a camera. Run
`yu agent serve` with its own certificate, or on `127.0.0.1` behind a proxy that
provides HTTPS, then on the same computer:

```bash
yu cloud pair --code
yu cloud pair --code --url https://yu.example.com/yu    # also shows a QR code
```

In the app choose **Connect manually** and enter the `https://` address and the
12-character code. The code can be redeemed once within 5 minutes; the phone then
has 2 minutes to connect. A new code replaces it and Ctrl-C withdraws it. The
phone gets the same `direct` authorization as with `--lan` and never needs a code
again, not even for a new address or certificate.

The command and `yu agent serve` must run as the same system user with the same
data directory, `~/.local/share/yuos` or `YUOS_USER_DATA_DIR`; otherwise a correct
code is refused with 403. `yu agent serve` prints the directory it uses when it
starts. If a systemd unit or container sets the variable, repeat it in the shell:

```bash
YUOS_USER_DATA_DIR=/srv/yu yu cloud pair --code
```

A reverse proxy must

- offer HTTPS with a certificate the phone trusts;
- forward the path after the address unchanged, without a path prefix of its own;
- pass on HTTP/1.1 WebSocket upgrades for `/api/phone-link`;
- allow connections to be idle for more than 30 seconds;
- not cache, redirect or require another sign-in for `/api/phone-pairing` and
  `/api/phone-link`.

It sees the code during the first pairing. Requests and content afterwards are
inside the encrypted channel. The Web UI still signs in with `serve.token`; the
app never needs it.

With `--json-events` the command prints:

| Line | When |
| --- | --- |
| `{"event":"pairing_code","code":string,"expires_at":integer}` | the code is ready, without dashes |
| `{"event":"pairing_claimed"}` | a phone redeemed the code |
| `{"status":"authorized","name":string}` | last line, exit code 0 |
| `{"event":"pairing_ended","reason":"expired"\|"handshake_expired"\|"cancelled"\|"replaced"}` | last line, exit code 1 |
| `{"error":string}` | last line for any other failure, exit code 1 |

## Bind a computer to an account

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
yu cloud status               # server, device id, phones with their authorizations, service state
yu cloud remove-phone <fingerprint> [--via direct|cloud]   # one phone
yu cloud unpair --via cloud   # end the account binding; direct phones stay
yu cloud unpair --via direct  # forget direct authorizations; the binding stays
yu cloud unpair               # everything, including this computer's identity
journalctl --user -u yuos-cloud.service
```

A removed phone is disconnected within 5 seconds. Unbinding works offline: the
command reports `"cloud_cleanup":"pending"`, and the connector asks the server to
delete the old record when it starts and every hour until that succeeds.

Removing the computer in the app has the effect of `unpair --via cloud`: the
connector receives 401 and removes the binding and every `cloud` authorization.

## Network

The computer needs outbound HTTPS/WebSocket access to the server. The
connector reconnects with exponential backoff up to 30 seconds.

Once paired in any way, it also listens on TCP 47913 for phones on the local network (private and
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
