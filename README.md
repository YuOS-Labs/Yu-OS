# Yu OS

<p align="center">
  <img src="assets/brand/yuos-symbol.svg" alt="" width="140">
</p>
<p align="center">
  <img src="assets/brand/yuos-wordmark.svg" alt="Yu OS" width="240">
</p>

<p align="center"><strong>The world’s first agent-native operating system from the future.</strong></p>

<p align="center">
  <a href="https://yuos.io"><img alt="Website" src="https://img.shields.io/badge/website-yuos.io-2563eb?style=flat-square"></a>
  <a href="https://github.com/YuOS-Labs/Yu-OS/actions/workflows/release.yml"><img alt="Release pipeline" src="https://img.shields.io/github/actions/workflow/status/YuOS-Labs/Yu-OS/release.yml?branch=main&style=flat-square"></a>
  <a href="LICENSE"><img alt="License" src="https://img.shields.io/badge/license-Apache--2.0-D22128?style=flat-square"></a>
  <a href="https://github.com/YuOS-Labs/Yu-OS/releases"><img alt="Release" src="https://img.shields.io/github/v/release/YuOS-Labs/Yu-OS?include_prereleases&style=flat-square"></a>
</p>

> **Yu OS is under active development; its architecture, APIs, and behavior may change significantly.**

## Why Yu OS is agent-native

Agent-native is the whole bet: the next operating system is one where the
assistant is not a tab you open but the layer the system runs through. Here
that means:

- **The AI is part of the system, not an app on top of it.** It runs as a
  privileged system service, not in a sandbox, so you can just ask the things
  an app could never reach — *"why is my network so slow?"*, *"why did that app
  just crash?"*, *"why can't I get online?"*, *"what's eating my disk?"* — and
  it actually looks at your processes, logs, network, and resources to answer.
- **It understands every app.** The agent can inspect which apps are installed
  and used, what permissions they have, what resources they can access, their
  activity and history, their logs, and the evidence behind a crash. It can
  connect that app context with the rest of the system instead of diagnosing
  each app in isolation.
- **One agent across every app.** Instead of a separate, siloed assistant inside
  each app, a single agent spans the whole machine — it can drive several apps
  in one request (read a document, draft an email, post a notification) and
  reasons from real system state, not just one app's view.
- **It remembers.** The agent has persistent memory across conversations: what
  you did in your apps, what changed on the system, your preferences, and
  context that carries from one app to the next — so you never re-explain
  yourself. It's your memory; you can review it and forget any of it, down to a
  single app.
- **Every app can use the system's models.** Apps call the built-in model layer
  through the [Yu OS SDK](yuos-sdk/README.md), whether the model runs locally or through a configured
  cloud provider. Developers can build AI-powered apps without embedding a
  model or rebuilding provider integration, credentials, consent, budgets,
  safety, and logging.
- **Local-first.** The system's intelligence belongs on your own machine, not
  someone else's servers. As edge hardware (CPU / GPU / NPU) matures, fully
  on-device "edge AI" becomes the default; today it runs local models where your
  hardware can handle it and falls back to cloud AI APIs where it can't —
  without changing how you use it.
- **Apps open up to the agent.** Every app publishes what it can do and the
  permissions it needs through the [`yuos-sdk`](yuos-sdk/) (Rust, Python,
  Node, Go). The agent can discover and call those APIs, then combine operations
  from multiple apps into complex workflows.
- **Safe by construction.** Every privileged action goes through a capability
  check and is recorded. The system Agent works with your full trust, while
  third-party apps and extensions get only what you allow.
  Primitives return structured, machine-readable data instead of scraped UI,
  and setting up, asking, chatting, and diagnosing are first-class parts of the
  OS. What still asks is bound to the exact validated capability rather than a
  coarse tool name; see [Capability-aware Agent consent](docs/capability-consent.md).

Together, the system-level agent, persistent memory, local-first model runtime,
scoped permission model, cross-app session store, audit trail, and app SDK form
one integrated agent-native OS layer.

Application products are developed in
[`yuos-app`](https://github.com/YuOS-Labs/yuos-app) and composed into signed
OS packages from an immutable source pin. Native Notifications now lives there
with its complete UI/MCP/config/util source; Yu OS retains notification
authority, durable state and delivery. The [migration plan](docs/app-product-redesign.md)
distinguishes source ownership from pending legacy data and visual cutovers.

## Desktop

The Yu OS desktop can be installed on Ubuntu 26.04 or used as part of a full
Yu OS installation.

<p align="center">
  <img src="assets/screenshots/yuos-desktop-preview.png" alt="Yu OS desktop with illustrated wallpaper and bottom dock" width="1000">
</p>

On Ubuntu, follow the [installation steps](#quick-start), then install the
desktop with `sudo apt install yuos-desktop-ubuntu`. For the experimental
desktop ISO or VM, see [Building the Yu OS Desktop Image](docs/building-desktop.md).

## Quick Start

<details>
<summary><strong>Ubuntu — install Yu OS without replacing Ubuntu</strong></summary>

Install the signed `yuos-core` package (`yu`, `yuosd` and the built-in Yu Agent)
on 64-bit Ubuntu (`amd64` or `arm64`). Once installed, it adds the App and
Helium sources used by the second update:

```bash
sudo install -d -m 0755 /usr/share/keyrings

curl -fsSL https://yuos-labs.github.io/Yu-OS/apt/yuos-archive-keyring.gpg \
  | sudo tee /usr/share/keyrings/yuos-archive-keyring.gpg >/dev/null

sudo tee /etc/apt/sources.list.d/yuos.sources >/dev/null <<'EOF'
Types: deb
URIs: https://yuos-labs.github.io/Yu-OS/apt
Suites: trixie
Components: main
Signed-By: /usr/share/keyrings/yuos-archive-keyring.gpg
Check-Valid-Until: yes
Allow-Insecure: no
Allow-Weak: no
Allow-Downgrade-To-Insecure: no
By-Hash: yes
EOF

sudo apt update
sudo apt install yuos-core
sudo apt update
sudo apt install yuos-apps-agent
```

On Ubuntu 26.04, add the Yu OS desktop and its Apps:

```bash
sudo add-apt-repository -y universe
sudo add-apt-repository -y multiverse
sudo apt install yuos-desktop-ubuntu
```

APT asks for the login screen. Keep `yuos-desktop-ubuntu` to sign in to the
Yu OS desktop, or choose `gdm3` for the Ubuntu desktop. Change it later with
`sudo dpkg-reconfigure yuos-desktop-ubuntu`.

Verify the daemon:

```bash
systemctl is-enabled yuosd.service
systemctl is-active yuosd.service
sudo systemctl status yuosd.service --no-pager
```

</details>

<details>
<summary><strong>WSL</strong></summary>

Download [`yuos-wsl-amd64.wsl`](https://github.com/YuOS-Labs/Yu-OS/releases/download/wsl/yuos-wsl-amd64.wsl)
(x64), then in PowerShell:

```powershell
wsl --install --from-file .\yuos-wsl-amd64.wsl --name yuos --version 2
```

Or [build it from source](CONTRIBUTING.md#build-a-wsl2-distribution).

</details>

<details>
<summary><strong>Docker / OrbStack — local build</strong></summary>

[Build the Docker image locally](CONTRIBUTING.md#build-the-rootfs--docker-image).

</details>

<details>
<summary><strong>Headless VM — experimental</strong></summary>

Build and boot the default headless QEMU image:

```bash
sudo ./build.sh vm
qemu-system-x86_64 -m 2G -nographic \
  -drive file=build/yuos-vm-amd64.qcow2,format=qcow2,if=virtio
```

On first boot, the serial console requires you to set a password for the
locked `yu` account before it starts the normal login prompt. The image ships
with no default password. Then log in as `yu` with the password you just set;
`sudo` uses the same password.

</details>

<details>
<summary><strong>ISO / VM — experimental</strong></summary>

Build a bootable desktop VM disk image and load it in VMware — see
[Building the Yu OS Desktop Image](docs/building-desktop.md) for the steps on
Windows (WSL2), macOS, and Linux.

</details>

<details>
<summary><strong>Bare-metal installation — hardware compatibility</strong></summary>

Build an [installable ISO](CONTRIBUTING.md#build-an-installable-iso), write it
to a USB drive, and boot it to install Yu OS with Calamares. Turn Secure Boot off
in the firmware first: the ISO's GRUB is unsigned, so with Secure Boot on the
firmware skips the USB drive without a message and boots the internal disk,
which looks like a hang on the vendor logo. Back up your data before changing
disk partitions. See the [desktop build guide](docs/building-desktop.md)
for prerequisites and [hardware enablement](docs/image-architecture.md#hardware-enablement)
for model-specific profiles, firmware requirements, and limitations. Apple
Silicon uses the [Asahi installation path](docs/image-architecture.md#experimental-vendor-kernels)
instead of Calamares.

**Common hardware support on every installation.** Yu OS uses the Debian
kernel from the hardware backports pin and includes:

- **Graphics:** Mesa OpenGL/Vulkan drivers, Intel/AMD/NVIDIA GPU firmware and
  VA-API video decoding. Install the proprietary NVIDIA driver on demand with
  `yuos-gpu-setup`.
- **Wi-Fi and Bluetooth:** Intel, Realtek, Qualcomm Atheros, Broadcom, Marvell
  and MediaTek firmware, NetworkManager and BlueZ.
- **Audio:** Intel SOF/HDA and Cirrus amplifier firmware, ALSA UCM profiles and
  PipeWire.
- **Input:** libinput keyboards, touchpads and touchscreens; libwacom pens.
- **Cameras:** USB/V4L2 webcams and libcamera through PipeWire.
- **Power:** UPower, power-profiles-daemon, display brightness control, Intel/AMD
  CPU microcode and, on x86, thermald.
- **Other devices:** fingerprint readers (fprintd), printers and scanners
  (CUPS/SANE), mobile broadband (ModemManager), firmware updates (fwupd) and,
  on arm64, Qualcomm SoC firmware.

Whether a component works depends on its upstream Linux driver. The table lists
model-specific additions on top of this common support; models without a check
mark have not been verified on hardware.

| Models / family | Verified | Model-specific additions |
| --- | :---: | --- |
| Microsoft Surface Laptop for Business 7th Edition, Intel (Surface Laptop 7) | ✅ | Surface driver pack: keyboard, touchpad, battery, audio, cameras, backlight, and sleep |
| Microsoft Surface Laptop 7, Snapdragon (13.8-inch and 15-inch) |  | Model-specific kernel, device trees, input, camera, firmware, and experimental audio/compute |
| Microsoft Surface Laptop 8, Snapdragon (13.8-inch and 15-inch) |  | Model-specific firmware, audio, input, and USB suspend integration |
| Microsoft Surface Pro 11 (LCD and OLED) |  | Touch/pen, cameras, Flex Keyboard, experimental audio, and ambient-light sensor |
| Lenovo ThinkPad T14s Gen 6, Snapdragon (`21N1` / `21N2`, LCD and OLED) |  | Board boot entry, camera device trees, and audio configuration |
| Samsung Galaxy Book4 Edge 14 |  | Board boot entry; keeps AOSS awake for resume |
| Lenovo Yoga Slim 7x |  | Board boot entry; bypasses simpledrm before the native display driver |
| ASUS Vivobook S 15 (X Elite and X1P-42-100); Zenbook A14 UX3407RA and UX3407QA (LCD and OLED) |  | Device-tree boot entry; other components depend on upstream Linux support for the board |
| Dell XPS 13 9345; Latitude 7455; Inspiron 14 Plus 7441 |  | Device-tree boot entry; other components depend on upstream Linux support for the board |
| HP EliteBook Ultra G1q; OmniBook X 14-fe0 and 14-fe1 |  | Device-tree boot entry; other components depend on upstream Linux support for the board |
| Lenovo ThinkBook 16 Gen 7 QOY; Medion SPRCHRGD 14 S1 |  | Device-tree boot entry; other components depend on upstream Linux support for the board |
| Lenovo Yoga Pro 7 14IAH10 |  | Audio routing |
| Acer Aspire 16 AI A16-11M |  | Audio configuration |
| ASUS ProArt PZ13 HT5306QA; Zenbook 14 UX3480QA; Zenbook A16 UX3607OA |  | Audio configuration; board-specific sleep and disk-unlock settings on the Zenbooks |
| ASUS ProArt P14 H7407BA (NVIDIA N1x) |  | Platform kernel, NVIDIA stack, and amplifier firmware/tuning |
| NVIDIA GB10 systems |  | Platform kernel and NVIDIA stack; system sleep disabled |
| ASUS ROG laptops, including Flow Z13 GZ302 |  | ASUS controls; detachable-touchpad classification on GZ302 |
| ASUS ExpertBook B9406; Zenbook UX5406AA |  | Display/backlight workarounds; touchpad pressure quirk on matching B9406 hardware |
| HP OmniBook 3 14-hz0 and 16-bz0, Snapdragon X |  | Audio configuration; excludes 16-ct0 |
| Framework Laptop 16 |  | Keyboard QMK HID access |
| Dell XPS with a Synaptics haptic touchpad (`VEN_06CB:00`) |  | Touchpad haptics |
| TUXEDO laptops matched by the vendor driver |  | Keyboard/backlight modules |
| Intel MacBook (`MacBook8,1`–`10,1`) and MacBook Pro (`MacBookPro13,1`–`14,3`) |  | NVMe resume workaround; matching Broadcom radio workarounds |
| Apple T2 Macs |  | Platform kernel, internal input, audio, fans, and local wireless firmware import |
| Apple Silicon M1–M3 models admitted by the installer; MacBook Neo J700 |  | Experimental Asahi boot/install path, matched kernel, graphics, and audio; excludes M3 Ultra and M4 or later |

</details>

<details>
<summary><strong>Azure Compute Gallery — generalized fixed VHD</strong></summary>

Build a generalized Hyper-V Generation 2 fixed VHD:

```bash
sudo ./build.sh azure
```

Azure supplies the administrator and SSH key for each VM through cloud-init.
See [Building an Azure Compute Gallery image](docs/building-azure.md) for
desktop builds and publishing commands.

</details>

<details>
<summary><strong>Updating an existing installation</strong></summary>

Package-level fixes to `yu`, `yuosd`, bundled apps, browser automation, and
systemd units do **not** require reinstalling the operating system or replacing
its image. Yu OS uses the same signed APT update path across WSL, installed
desktop/VM systems, Azure instances, and long-running containers:

```bash
sudo apt update
sudo apt full-upgrade
```

See [Updating Yu OS](docs/updating.md) for repository checks, setup for older
images, service restart behavior, container guidance, and the exceptional cases
that require a new image.

</details>

### Drive the OS with the agent

Call structured system primitives directly, or ask the built-in agent to choose
and combine them:

```bash
yu  # list primitives
yu app web read https://example.com  # fetch URL → {url, title, text, links}
yu agent setup text  # configure the conversational text model
yu agent ask "why is my network so slow right now?"
yu agent ask "why did my last app crash?"
yu agent chat  # interactive REPL with cross-app memory
```

### Use a ChatGPT plan for language models

In **Settings → AI → Models → Language model**, choose **OpenAI → ChatGPT**,
approve Yu OS in the system browser, select an available model and save.
Use **Test connection** to probe the saved model. This sends a real request
against the authorized plan. Model availability depends on the account and
[OpenAI preview](https://developers.openai.com/siwc/token-sharing-open-source/sign-in).

The desktop CLI equivalents are `yu agent setup text chatgpt-login`,
`yu agent setup text chatgpt-models`, `yu agent setup text apply --provider chatgpt --model <slug>`
and `yu agent setup text chatgpt-logout`. Refresh the list to renew expired
access when a refresh token is available. The OS keeps one registration per
desktop user in the encrypted credential store. Signing out clears local tokens
and attempts remote refresh-token revocation. Registration identity is retained
for reauthorization. Activities requiring an enforced output cap cannot use this
plan. Stored keys and environment variables remain separate OpenAI modes.

### Check a local ChatGPT account

Run `yuos-openai-account` as your desktop user. It asks the ChatGPT desktop
app's bundled Codex or a Codex CLI on PATH for the current account. Use
`--show-email` to include the email when available. The default JSON response
only reports `signed_in`, `signed_out`, `other_auth`, `not_installed` or
`unavailable`. The last two return exit code 1.

If you only signed in on the ChatGPT website, run `yuos-openai-account --login`
to authorize Codex in your browser, then check again. Browser sessions stay in
the browser. This check does not configure Yu Agent, verify model access or
replace the OpenAI API key in Settings.

## License

Apache-2.0 for original Yu OS components. See the [`NOTICE`](NOTICE) for
vendored sources and their upstream licenses.
