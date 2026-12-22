# Yu OS desktop

Yu OS uses [Hyprland](hyprland-yuos/MODULE.md) with the OS-owned
[Desktop Shell source](desktop-shell/), including Quickshell, Caelestia and
their private runtime. `yuos-desktop` builds and carries the Shell; there is
no separate Shell release or App package.
See [Hyprland Integration](hyprland-yuos/MODULE.md) for staging and login.

The OS owns greetd/PAM login, display and App authority, system services,
and the native Agent interface. The Agent's terminal and Web use do not
depend on the desktop. Existing Apps keep their identities and shared
toolkit without requiring the previous shell.

New user accounts start with neutral GTK 3 and GTK 4 styles from `/etc/skel`,
keeping client-side title bars aligned with the Shell. They also start with an
unencrypted default keyring, so Apps never ask for a keyring password after
automatic or fingerprint sign-in, or after an administrator password reset.
The Ubuntu package leaves new accounts' keyrings to the host.

`yuos-core` owns the graphical Agent and its runtime libraries. Its XDG
window is independent of this desktop; cross-desktop runtime acceptance is
not established. `yuos-desktop` owns the Hyprland supervisor/session client,
`yuos-file-manager`, native PAM module, greetd policy and lockscreen.
`yuos-core` retains common
GUI authority and isolation; installing the Agent never adds a compositor
lease or an alternative managed-App permission path.

Build the native Media Player in the `yuos-app` checkout with
`python3 tools/native_build.py media-player build`.

- [Build a VM image](../docs/building-desktop.md)
- [Build an Azure image](../docs/building-azure.md)
- [Source origins and licenses](PROVENANCE.md)
- [Installed login and updates](../crates/yuos-display-registry/MODULE.md)
- [Agent visual window control](../docs/desktop-vision.md)
