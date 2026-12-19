# Phone access through Yu cloud

The Yu app reaches a computer from any network through the yuos-cloud relay.
Requests and notifications are end-to-end encrypted between the phone and the
computer; the relay only sees account, device and routing metadata.
`yu agent serve` is not required and no inbound port is opened.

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

## Notifications

Unread notifications with the `immediate` delivery policy are sealed to each
authorized phone and pushed through APNs. The phone decrypts them locally and
labels them with the computer's name.
