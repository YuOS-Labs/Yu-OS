# Auto-start the frosted-glass Quickshell installer on tty1 once the live
# user has logged in.

if [ -z "${WAYLAND_DISPLAY:-}" ] && [ -z "${DISPLAY:-}" ] && [ "$(tty 2>/dev/null)" = "/dev/tty1" ]; then
    echo "Starting Yu OS installer..."
    sudo install -d -m 0700 /run/yuos-installer-runtime
    sudo \
        XDG_RUNTIME_DIR=/run/yuos-installer-runtime \
        XDG_SEAT="${XDG_SEAT:-seat0}" \
        XDG_VTNR="${XDG_VTNR:-1}" \
        XDG_SESSION_ID="${XDG_SESSION_ID:-}" \
        WLR_RENDERER=pixman \
        WLR_NO_HARDWARE_CURSORS=1 \
        QT_QPA_PLATFORM=wayland \
        QT_QUICK_BACKEND=software \
        QS_NO_RELOAD_POPUP=1 \
        LANG="${LANG:-C.UTF-8}" \
        cage -s -- /usr/libexec/yuos-installer >/tmp/yuos-installer.log 2>&1 || true
fi
