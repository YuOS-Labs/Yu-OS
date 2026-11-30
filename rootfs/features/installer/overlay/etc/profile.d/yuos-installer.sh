# Auto-start the frosted-glass Quickshell installer on tty1 once the live
# user has logged in.

if [ -z "${WAYLAND_DISPLAY:-}" ] && [ -z "${DISPLAY:-}" ] && [ "$(tty 2>/dev/null)" = "/dev/tty1" ]; then
    echo "Starting Yu OS installer..."
    sudo install -d -m 0700 /run/yuos-installer-runtime
    exec sudo \
        XDG_RUNTIME_DIR=/run/yuos-installer-runtime \
        WLR_RENDERER=pixman \
        WLR_NO_HARDWARE_CURSORS=1 \
        QT_QPA_PLATFORM=wayland \
        QT_QUICK_BACKEND=software \
        QS_NO_RELOAD_POPUP=1 \
        LANG="${LANG:-C.UTF-8}" \
        cage -s -- /usr/libexec/yuos-installer >/dev/null 2>&1
fi
