# Yu OS rootfs features

This directory contains composable units that `rootfs/build.sh` applies to
the bootstrapped Debian rootfs to produce different distribution flavours.
A feature is a directory with up to two files:

| File | Purpose |
|---|---|
| `packages.txt` | apt packages installed in the chroot (one per line, `#` for comments) |
| `install.sh` | Arbitrary shell run on the **host** with `$ROOTFS`, `$PROJECT_DIR`, `$YUOS_VERSION` set |

Both are optional. `packages.txt` runs first, then `install.sh`.

## Available features

| Feature | What it adds |
|---|---|
| `kernel-platform` | Opt-in vendor kernel, selected firmware/driver stack and boot settings for `YUOS_PLATFORM`, after the standard kernel and image features |
| `base` | Core CLI tools, Node.js 24 (+ pnpm/typescript/tsx), Python apt packages, runtime dirs, `/etc/yuos/profile.sh` sourcing, version injection |
| `yuos-core` | `yuos-core` plus `yuos-base`. Platform binaries, SDK/runtime, OS integration, Yu Agent and skills; separately checked App APT packages supply the headless/support/library set |
| `browser` | Chromium executable and target runtime integration for the browser bridge shipped by `yuos-core` |
| `qwen3-embedding` | Downloads the official Hugging Face `Qwen/Qwen3-Embedding-0.6B-GGUF` (`Q8_0`) model into `/var/lib/yuos/models/qwen3-embedding-0.6b/v1` and installs the Vulkan build of the validated `llama-cpp` engine in `/var/lib/yuos/engines` |
| `qwen3-asr` | Installs the offline `qwen3-asr-1.7b` speech-to-text model and validated `llama-cpp` engine in `/var/lib/yuos`; desktop profiles include it with `qwen3-embedding` and `melotts` so first-run setup can choose local models without downloads |
| `melotts` | Installs the offline `melotts-zh-en` voice model and pinned `sherpa-onnx` engine in `/var/lib/yuos`; desktop profiles include it so voice-triggered Agent replies are spoken without setup |
| `desktop` | Packages the OS compositor, services and release-authenticated OS Shell, then installs ordinary Yu OS Apps from checked independent APT packages. Set `DESKTOP_SKIP=1` for runtime deps + overlay only, never a completed desktop. |
| `copilot-cli` | Installs `@github/copilot` globally via npm so `copilot` is on every user's `$PATH`. Used by the external Terminal product's `@`-trigger AI integration. |
| `systemd` | Yu OS system services plus `systemd-coredump`, so the system agent can diagnose process crashes on desktop and headless images. |
| `vm` | Hypervisor-neutral serial console, GRUB command line, serial getty, and VM power defaults. Does not create a user or install a provider agent. |
| `local-user` | Enables graphical owner creation on fresh local desktop images, or configures one-time serial password setup for the locked headless `yu` account in a VM. |
| `cloud-init` | Provider-neutral cloud provisioning, SSH, root filesystem growth, and locked root account. |
| `azure` | Azure datasource policy, WALinuxAgent, Hyper-V daemons/initramfs modules, and Azure serial-console settings. Requires `cloud-init`. |
| `vmware` | Optional VMware Tools guest integration (`open-vm-tools`, `open-vm-tools-desktop`) for VMware Fusion / Workstation / ESXi images. Include only for VMware builds, after `systemd`. |

Default feature set (when no `--features` is given): `base,yuos-core,browser`.
Docker and WSL use the headless Yu OS runtime feature set:
`base,yuos-core,browser,systemd,gpu-drivers,apt-source,qwen3-embedding`. This is
the full non-desktop OS surface: Yu OS's own `yu`/`yuosd` agent runtime, apps,
skills, browser automation, service units, local embedding stack, and upgrade
source. This feature set builds on both amd64 and arm64 (WSL/Docker arm64 are
Linux targets). In every system target, systemd starts
`yuosd.service` as part of boot. The shared rootfs contains no target-specific
human account: WSL creates one through its first-launch OOBE, while Docker
creates the account requested through its runtime environment.
Target-specific boot/install features (`kernel`, `grub-disk`, `vm`,
`local-user`, `cloud-init`, `azure`, `vmware`, `live`, `installer`), desktop
UI, and third-party agent providers
(`copilot-cli`) are opt-in.

The personal-file semantic daemon uses these real local embeddings; Recoll
remains the separate full-text index. Its default roots are the owner's
Documents, Desktop and Downloads, not the entire system or every binary
format. Workspace tags control retrieval visibility, not global indexing.
The fixed inference helper uses the system model/engine registry, never a
cloud fallback. A short Qwen3 inference needs about 3 GiB of RAM, and the
existing semantic user unit has an 8 GiB memory ceiling covering its model
child. See [installed index behavior](../../docs/updating.md#local-personal-file-vector-index).

The default headless VM has no known password. On its first serial-console
boot, `yuos-local-first-login.service` blocks the normal getty until the user
sets a password for the locked `yu` account. Later logins and `sudo` use that
password. Azure profiles do not include `local-user`; their identity remains
entirely cloud-init managed.

Supported feature combinations are centralized in
`scripts/lib/image-profiles.sh`. Features define capabilities; targets define
artifact formats and finalization.

## Usage

```bash
# Default — same as the legacy invocation
sudo ./rootfs/build.sh

# Headless rootfs without a Chromium renderer
sudo ./rootfs/build.sh --features base,yuos-core

# Headless rootfs without Yu OS (just Debian + Node)
sudo ./rootfs/build.sh --features base

# Desktop VMware image rootfs with VMware Tools guest integration
sudo ./rootfs/build.sh --features base,yuos-core,systemd,kernel,desktop,vmware,grub-disk,vm,apt-source,local-user

# Generalized Azure rootfs (the azure target also performs final cleanup)
sudo ./rootfs/build.sh --features base,yuos-core,systemd,kernel,grub-disk,vm,cloud-init,azure
```

## Adding a new feature

1. Create `rootfs/features/<your-feature>/`.
2. Drop a `packages.txt` and/or executable `install.sh`.
3. Use it from a target build script via `--features`.

`install.sh` runs on the **host** (not in chroot) so it can `cp` from the
project dir, `sed` overlay files, etc. Use `chroot "$ROOTFS" ...` when you
need to execute commands inside the rootfs.
