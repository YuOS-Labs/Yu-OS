if _G.__yuos_etc_hyprland_loading then
    return
end
_G.__yuos_etc_hyprland_loading = true

hl.monitor({ output = "", mode = "preferred", position = "auto", scale = "auto" })

local function yuos_has_hw_gpu()
    local f = io.open("/dev/dri/renderD128", "r")
    if f then
        f:close()
        return true
    end
    return false
end

local hw_gpu = yuos_has_hw_gpu()

hl.config({
    general = {
        gaps_in = 6,
        gaps_out = 12,
        gaps_workspaces = 48,
        border_size = 1,
        resize_on_border = true,
        extend_border_grab_area = 16,
        hover_icon_on_border = true,
        col = {
            active_border = "rgba(00000018)",
            inactive_border = "rgba(00000010)",
        },
    },
    decoration = {
        rounding = 14,
        shadow = {
            enabled = hw_gpu,
            range = 18,
            render_power = 3,
            color = "rgba(00000022)",
            color_inactive = "rgba(00000012)",
        },
        blur = {
            enabled = hw_gpu,
            xray = true,
            size = 8,
            passes = 3,
            vibrancy = 0.22,
        },
    },
    input = {
        follow_mouse = 2,
        sensitivity = 0.0,
        natural_scroll = false,
        left_handed = false,
        touchpad = {
            clickfinger_behavior = true,
            tap_to_click = true,
            tap_button_map = "lrm",
            tap_and_drag = true,
            drag_lock = 0,
            natural_scroll = true,
            disable_while_typing = true,
            scroll_factor = 1.0,
            drag_3fg = 0,
        },
    },
    cursor = {
        no_warps = true,
    },
    binds = {
        hide_special_on_workspace_change = true,
    },
    gestures = {
        workspace_swipe_distance = 260,
        workspace_swipe_cancel_ratio = 0.25,
        workspace_swipe_min_speed_to_force = 6,
        workspace_swipe_invert = true,
        workspace_swipe_create_new = false,
        workspace_swipe_use_r = false,
    },
    debug = {
        suppress_errors = true,
    },
    misc = {
        focus_on_activate = true,
        disable_hyprland_logo = true,
        disable_splash_rendering = true,
        -- The Yu OS supervisor owns compositor lifetime and the OS owns dialogs.
        disable_watchdog_warning = true,
        disable_hyprland_guiutils_check = true,
        disable_xdg_env_checks = true,
        enable_anr_dialog = true,
        anr_missed_pings = 3,
    },
})

-- The Surface Laptop Ultra keyboard can deliver a key release over 100 ms late.
hl.device({ name = "mshw0794:00-045e:0cc7-keyboard", repeat_delay = 500 })

hl.curve("yuos-ease",  { type = "bezier", points = { {0.22, 1}, {0.36, 1} } })
hl.curve("yuos-space", { type = "bezier", points = { {0.19, 1}, {0.22, 1} } })
hl.curve("yuos-hold",  { type = "bezier", points = { {1, 0}, {1, 0} } })

-- A window springs open and into its place, and fades away when it closes. `speed` plays no
-- part in a spring.
hl.curve("yuos-open", { type = "spring", mass = 1, stiffness = 420, damping = 33 })
hl.curve("yuos-move", { type = "spring", mass = 1, stiffness = 380, damping = 36 })

hl.animation({ leaf = "windowsIn",   enabled = true, speed = 1, spring = "yuos-open", style = "popin 90%" })
hl.animation({ leaf = "windowsOut",  enabled = true, speed = 1.7, bezier = "yuos-ease", style = "popin 94%" })
hl.animation({ leaf = "fadeIn",      enabled = true, speed = 1.4, bezier = "yuos-ease" })
hl.animation({ leaf = "fadeOut",     enabled = true, speed = 1.3, bezier = "yuos-ease" })
hl.animation({ leaf = "windowsMove", enabled = true, speed = 1, spring = "yuos-move" })
-- GTK apps close and reopen Fcitx's candidate window on every keystroke. A slow
-- fade leaves a trail and no fade flickers, so the closed one stays unchanged
-- just long enough for the next to open.
hl.animation({ leaf = "fadePopupsIn",  enabled = false })
hl.animation({ leaf = "fadePopupsOut", enabled = true, speed = 0.4, bezier = "yuos-hold" })

hl.animation({ leaf = "workspacesIn",  enabled = true, speed = 4.6, bezier = "yuos-space", style = "slide" })
hl.animation({ leaf = "workspacesOut", enabled = true, speed = 4.6, bezier = "yuos-space", style = "slide" })

-- The Shell animates its own glass, and blurs what lies behind it.
hl.layer_rule({
    name = "yuos-glass",
    match = { namespace = "^caelestia-(drawers|yuos-(top-bar|top-menu|island|pointer-menu|widget-gallery|switcher|permission-review|polkit|anr|nearby-prompt|text-action))$" },
    no_anim = true,
    ignore_alpha = 0.05,
    xray = false,
})

hl.layer_rule({
    name = "yuos-theme-reveal",
    match = { namespace = "^caelestia-yuos-theme-reveal$" },
    no_anim = true,
})

hl.layer_rule({
    name = "yuos-welcome",
    match = { namespace = "^yuos-welcome$" },
    no_anim = true,
})

hl.layer_rule({
    name = "yuos-genie",
    match = { namespace = "^caelestia-yuos-genie$" },
    no_anim = true,
    no_screen_share = true,
})

hl.layer_rule({
    name = "yuos-mission-control",
    match = { namespace = "^(caelestia-)?yuos-mission-control$" },
    no_anim = true,
})

hl.layer_rule({
    name = "yuos-launchpad",
    match = { namespace = "^(caelestia-)?yuos-launchpad$" },
    no_anim = true,
})

hl.layer_rule({
    name = "yuos-area-picker",
    match = { namespace = "^caelestia-yuos-area-picker$" },
    no_anim = true,
})

hl.layer_rule({
    name = "yuos-file-picker",
    match = { namespace = "^caelestia-yuos-file-picker$" },
    no_anim = true,
})

hl.layer_rule({
    name = "yuos-launcher",
    match = { namespace = "^launcher$" },
    no_anim = true,
})

-- The Agent voice card resizes its surface while being dragged; an animated
-- position would shift pointer coordinates mid-drag and spring on release.
hl.layer_rule({
    name = "yuos-agent",
    match = { namespace = "^yuos-agent$" },
    no_anim = true,
})

hl.window_rule({
    name = "yuos-all-floating",
    match = { class = "^.*$" },
    float = true,
    no_blur = true,
    rounding = 12,
})

hl.window_rule({
    name = "yuos-permission-request",
    match = { class = "^yuos-desktop-reviews$" },
    float = true,
    center = true,
    rounding = 14,
    border_size = 0,
})

hl.window_rule({
    name = "yuos-floating-apps",
    match = { class = "^(com\\.yuos\\..*|YuOS-Agent|Mail)$" },
    float = true,
    center = true,
    size = { 980, 640 },
    rounding = 12,
})

hl.window_rule({
    name = "yuos-floating-browser",
    match = { class = "^(Helium|helium|net\\.imput\\.helium|helium-browser|chromium|firefox|com\\.yuos\\.Browser).*$" },
    float = true,
    center = true,
    size = { 1280, 820 },
    rounding = 12,
})

local shell_ipc = "/usr/lib/yuos/system-desktop/bin/yuos-desktop-shell ipc -p /usr/lib/yuos/system-desktop/resources/usr/share/yuos-desktop-shell/shell.qml call -- "

hl.bind("SUPER + Q", hl.dsp.window.close())
hl.bind("ALT + F4",  hl.dsp.window.close())
local function yuos_switch_window(direction)
    return function()
        _G.__yuos_switcher_active = true
        hl.exec_cmd(shell_ipc .. "switcher " .. direction)
    end
end
hl.bind("ALT + Tab", yuos_switch_window("next"))
hl.bind("ALT + SHIFT + Tab", yuos_switch_window("prev"))
if not _G.__yuos_switcher_release_hooked then
    _G.__yuos_switcher_release_hooked = true
    hl.on("input.keyboard.key", function(keycode, _time, state)
        if not _G.__yuos_switcher_active then
            return
        end
        -- Alt or Super; Settings can move the switcher to Super.
        if (keycode == 64 or keycode == 108 or keycode == 133 or keycode == 134) and state == 0 then
            _G.__yuos_switcher_active = false
            hl.exec_cmd(shell_ipc .. "switcher commit")
        elseif keycode == 9 and state ~= 0 then
            _G.__yuos_switcher_active = false
            hl.exec_cmd(shell_ipc .. "switcher cancel")
        end
    end)
end
hl.bind("SUPER + F", hl.dsp.window.fullscreen())
hl.bind("SUPER + L", hl.dsp.exec_cmd("loginctl lock-session"))
hl.bind("SUPER + E", hl.dsp.exec_cmd("/usr/libexec/yuos-app-launch -- /usr/lib/yuos/apps/yuos-files/bin/yuos-files --gui"))
hl.bind("SUPER + T", hl.dsp.exec_cmd("/usr/libexec/yuos-app-launch -- /usr/lib/yuos/apps/yuos-term/bin/yuos-term"))
hl.bind("SUPER + Return", hl.dsp.exec_cmd("/usr/libexec/yuos-app-launch -- /usr/lib/yuos/apps/yuos-term/bin/yuos-term"))
hl.bind("SUPER + I", hl.dsp.exec_cmd("/usr/libexec/yuos-app-launch -- /usr/lib/yuos/apps/yuos-settings/bin/yuos-settings --gui"))
hl.bind("SUPER + Space", hl.dsp.exec_cmd("/usr/libexec/yuos-app-launch -- /usr/bin/yuos-launcher"))
hl.bind("SUPER + V", hl.dsp.exec_cmd("/usr/libexec/yuos-app-launch -- /usr/local/bin/yu app yuos-clipboard-history --gui"))
local agent_ui = "/usr/local/bin/yuos-agent-ui"
local function yuos_mono_ms()
    local f = io.open("/proc/uptime", "r")
    if not f then
        return _G.__yuos_last_key_ms or 0
    end
    local sec = f:read("*n")
    f:close()
    return sec and math.floor(sec * 1000) or (_G.__yuos_last_key_ms or 0)
end
local function yuos_ptt_start(trigger_kc, temporary)
    if _G.__yuos_ptt_key then
        return
    end
    local now = yuos_mono_ms()
    local last_tap = _G.__yuos_copilot_last_tap_ms
    if (trigger_kc == 201 or trigger_kc == 591)
        and not temporary
        and last_tap
        and (now - last_tap) >= 0
        and (now - last_tap) <= 450
    then
        _G.__yuos_copilot_last_tap_ms = nil
        pcall(hl.exec_cmd, agent_ui .. " --live-voice")
        return
    end
    _G.__yuos_copilot_last_tap_ms = nil
    _G.__yuos_ptt_key = trigger_kc
    _G.__yuos_ptt_temp = temporary and true or false
    _G.__yuos_ptt_start_ms = now
    pcall(hl.exec_cmd, agent_ui .. (temporary and " --ptt-start-temp" or " --ptt-start"))
end
local function yuos_ptt_stop()
    local active = _G.__yuos_ptt_key
    if not active then
        return
    end
    local was_temp = _G.__yuos_ptt_temp
    local started = _G.__yuos_ptt_start_ms or 0
    local now = yuos_mono_ms()
    _G.__yuos_ptt_key = nil
    _G.__yuos_ptt_temp = false
    _G.__yuos_ptt_start_ms = nil
    if (active == 201 or active == 591)
        and not was_temp
        and (now - started) >= 0
        and (now - started) <= 360
    then
        _G.__yuos_copilot_last_tap_ms = now
    else
        _G.__yuos_copilot_last_tap_ms = nil
    end
    pcall(hl.exec_cmd, agent_ui .. " --ptt-stop")
end
_G.__yuos_ptt_start_fn = yuos_ptt_start
_G.__yuos_ptt_key_handler = function(keycode, time_ms, state)
    if type(time_ms) == "number" then
        _G.__yuos_last_key_ms = time_ms
    end
    if keycode == 50 or keycode == 62 then
        local field = keycode == 50 and "__yuos_lshift_down_ms" or "__yuos_rshift_down_ms"
        if state == 1 then
            if not _G[field] then
                _G[field] = time_ms or 0
            end
        elseif state == 0 then
            _G[field] = nil
        end
    elseif state == 1
        and keycode ~= 201 and keycode ~= 591
        and keycode ~= 133 and keycode ~= 134
    then
        _G.__yuos_copilot_last_tap_ms = nil
    end
    local active = _G.__yuos_ptt_key
    if not active then
        return
    end
    if state == 1 and keycode == 9 then
        _G.__yuos_ptt_key = nil
        _G.__yuos_ptt_temp = false
        _G.__yuos_ptt_start_ms = nil
        _G.__yuos_copilot_last_tap_ms = nil
        return
    end
    if state ~= 0 then
        return
    end
    if keycode == active
        or (active == 201 and (keycode == 133 or keycode == 134 or (not _G.__yuos_ptt_temp and (keycode == 50 or keycode == 62))))
        or (active == 38 and (keycode == 133 or keycode == 134 or keycode == 50 or keycode == 62))
    then
        yuos_ptt_stop()
    end
end
hl.bind("SUPER + A", hl.dsp.exec_cmd(agent_ui .. " --open-app"))
hl.bind("SUPER + SHIFT + A", function() _G.__yuos_ptt_start_fn(38, false) end)
hl.bind("SUPER + SHIFT + code:201", function()
    local now = _G.__yuos_last_key_ms or 0
    -- The Copilot key itself sends Shift (left or right) with F23; only a Shift held
    -- before it asks for a temporary chat.
    local function held_before(down_ms)
        return down_ms ~= nil and (now - down_ms) >= 50
    end
    local is_temp = held_before(_G.__yuos_lshift_down_ms) or held_before(_G.__yuos_rshift_down_ms)
    _G.__yuos_ptt_start_fn(201, is_temp)
end)
hl.bind("XF86Assistant", function() _G.__yuos_ptt_start_fn(591, false) end)
hl.bind("SHIFT + XF86Assistant", function() _G.__yuos_ptt_start_fn(591, true) end)
if not _G.__yuos_ptt_release_hooked then
    _G.__yuos_ptt_release_hooked = true
    hl.on("input.keyboard.key", function(keycode, time_ms, state)
        if _G.__yuos_ptt_key_handler then
            _G.__yuos_ptt_key_handler(keycode, time_ms, state)
        end
    end)
end
_G.__yuos_agent_ptt_v3 = true
_G.__yuos_agent_ptt_v4 = true
_G.__yuos_etc_ptt_v4 = true
_G.__yuos_dictation_ui = agent_ui
_G.__yuos_dictation_toggle_fn = function()
    hl.exec_cmd(_G.__yuos_dictation_ui .. " --dictation-toggle")
end
if not _G.__yuos_dictation_toggle_hooked then
    _G.__yuos_dictation_toggle_hooked = true
    _G.__yuos_dictation_ctrl_down = false
    _G.__yuos_dictation_alt_down = false
    _G.__yuos_dictation_combo_active = false
    hl.on("input.keyboard.key", function(keycode, _time, state)
        if keycode == 37 then
            _G.__yuos_dictation_ctrl_down = state ~= 0
        elseif keycode == 64 then
            _G.__yuos_dictation_alt_down = state ~= 0
        end
        local combo_down = _G.__yuos_dictation_ctrl_down and _G.__yuos_dictation_alt_down
        if combo_down and not _G.__yuos_dictation_combo_active then
            _G.__yuos_dictation_combo_active = true
            if _G.__yuos_dictation_toggle_fn then
                _G.__yuos_dictation_toggle_fn()
            end
        elseif not combo_down then
            _G.__yuos_dictation_combo_active = false
        end
    end)
end
hl.on("hyprland.start", function()
    hl.exec_cmd("QT_QUICK_BACKEND=software QS_NO_RELOAD_POPUP=1 QS_DISABLE_CRASH_HANDLER=1 "
        .. "exec /usr/lib/yuos/system-desktop/bin/yuos-desktop-shell --path /usr/share/yuos/oobe/welcome.qml")
end)
if os.getenv("WAYLAND_DISPLAY") and os.getenv("WAYLAND_DISPLAY") ~= "" then
    pcall(hl.exec_cmd, agent_ui .. " --overlay --hidden")
else
    hl.on("hyprland.start", function()
        pcall(hl.exec_cmd, agent_ui .. " --overlay --hidden")
    end)
end
local function yuos_shell_preferences()
    local f = io.open((os.getenv("HOME") or "") .. "/.local/share/yuos/apps/desktop-shell/quiet-desktop.json")
    local raw = f and f:read("*a") or ""
    if f then
        f:close()
    end
    return raw
end
-- Long right press on selected text, chosen in Settings > Mouse (off | translate | rewrite | custom).
local function yuos_long_right_press_action()
    return yuos_shell_preferences():match('"longRightPress"%s*:%s*"(%a+)"') or "translate"
end
if yuos_long_right_press_action() ~= "off" then
    pcall(hl.on, "input.mouse.longpress", function(x, y)
        pcall(hl.exec_cmd, shell_ipc .. string.format("textAction run %d %d", math.floor(x), math.floor(y)))
    end)
end
local desktop_lock = "/usr/bin/python3 /usr/lib/yuos/system-desktop/resources/usr/share/yuos-desktop-shell/utils/scripts/desktop_lock.py"
local yuos_power_commands = {
    suspend = "systemctl suspend-then-hibernate || systemctl suspend",
    hibernate = "systemctl hibernate",
    poweroff = "systemctl poweroff",
}
local function yuos_read(cmd)
    local p = io.popen(cmd)
    local out = p and p:read("*a") or ""
    if p then
        p:close()
    end
    return out
end
-- Windows-style "Lid & power button controls", written by Settings > Power & battery.
local function yuos_power_setting(name)
    local on_ac = yuos_read("cat /sys/class/power_supply/*/online 2>/dev/null"):find("1") ~= nil
    local f = io.open((os.getenv("HOME") or "") .. "/.config/cosmic/com.yuos.Idle/v1/" .. name .. "_on_" .. (on_ac and "ac" or "battery"))
    local action = f and (f:read("*a") or ""):match("%a+")
    if f then
        f:close()
    end
    return action or "suspend"
end
local function yuos_lid_display()
    local internal
    local external = false
    for _, m in ipairs(hl.get_monitors({ all = true })) do
        if m.name:match("^eDP") or m.name:match("^LVDS") or m.name:match("^DSI") then
            internal = m
        elseif m.enabled then
            external = true
        end
    end
    if not internal then
        return
    end
    local closed = yuos_read("cat /proc/acpi/button/lid/*/state 2>/dev/null"):find("closed") ~= nil
        and yuos_power_setting("lid_close") == "nothing"
    if closed and external and internal.enabled then
        hl.monitor({
            output = internal.name,
            mode = string.format("%dx%d@%.3f", internal.width, internal.height, internal.refresh_rate),
            position = string.format("%dx%d", internal.x, internal.y),
            scale = tostring(internal.scale),
            disabled = true,
        })
    elseif not (closed and external) and not internal.enabled then
        hl.monitor({ output = internal.name, disabled = false })
    end
    if closed and not external then
        hl.dispatch(hl.dsp.dpms({ action = "off", monitor = internal.name }))
    end
end
_G.__yuos_lid_display = yuos_lid_display
-- Wait for logind's resume signal; sleep again while the lid stays closed and
-- the current lid setting is still sleep. Repeated quick wakes stop it.
local yuos_lid_resleep = "flock -n \"$XDG_RUNTIME_DIR/yuos-lid-sleep.lock\" sh -c '"
    .. "last=$(date +%%s); quick=0; "
    .. "while r=$(busctl --system wait /org/freedesktop/login1 org.freedesktop.login1.Manager PrepareForSleep); do "
    .. "case $r in *false*) ;; *) continue ;; esac; "
    .. "grep -q closed /proc/acpi/button/lid/*/state || exit 0; "
    .. "p=ac; grep -qs 1 /sys/class/power_supply/*/online || p=battery; "
    .. "a=$(grep -o \"[a-z]*\" \"$HOME/.config/cosmic/com.yuos.Idle/v1/lid_close_on_$p\" 2>/dev/null | head -n 1); "
    .. "[ \"${a:-suspend}\" = suspend ] || exit 0; "
    .. "now=$(date +%%s); if [ $((now - last)) -lt 30 ]; then quick=$((quick + 1)); else quick=0; fi; "
    .. "[ $quick -lt 3 ] || exit 0; last=$now; %s; done'"
hl.bind("switch:on:Lid Switch", function()
    local command = yuos_power_commands[yuos_power_setting("lid_close")]
    if command == yuos_power_commands.suspend then
        hl.exec_cmd(string.format(yuos_lid_resleep, command))
        hl.exec_cmd(command)
    elseif command then
        hl.exec_cmd(command)
    else
        yuos_lid_display()
    end
end, { locked = true })
hl.bind("switch:off:Lid Switch", function()
    yuos_lid_display()
    hl.dispatch(hl.dsp.dpms({ action = "on" }))
end, { locked = true })
-- The wake-up press after resume reaches the compositor too; ignore it like logind's holdoff.
local yuos_resume_guard = "for u in systemd-suspend systemd-suspend-then-hibernate systemd-hibernate; do "
    .. "s=$(systemctl show -P ActiveState $u.service); t=$(systemctl show -P InactiveEnterTimestamp $u.service); "
    .. "{ [ \"$s\" = active ] || [ \"$s\" = activating ] || [ $(( $(date +%s) - $(date +%s -d \"${t:-@0}\") )) -lt 5 ]; } && echo y; done"
hl.bind("XF86PowerOff", function()
    if yuos_read(yuos_resume_guard):find("y") then
        return
    end
    local action = yuos_power_setting("power_button")
    if _G.__yuos_display_off then
        _G.__yuos_display_off = false
        hl.dispatch(hl.dsp.dpms({ action = "on" }))
    elseif action == "display" then
        _G.__yuos_display_off = true
        hl.dispatch(hl.dsp.dpms({ action = "off" }))
    elseif yuos_power_commands[action] then
        hl.exec_cmd(yuos_power_commands[action])
    end
end, { locked = true })
hl.config({ misc = { mouse_move_enables_dpms = true } })
if not _G.__yuos_power_hooked then
    _G.__yuos_power_hooked = true
    hl.on("input.keyboard.key", function(keycode, _time, state)
        if _G.__yuos_display_off and state ~= 0 and keycode ~= 124 then
            _G.__yuos_display_off = false
            hl.dispatch(hl.dsp.dpms({ action = "on" }))
        end
    end)
    hl.on("monitor.added", function() _G.__yuos_lid_display() end)
    hl.on("monitor.removed", function() _G.__yuos_lid_display() end)
end
pcall(yuos_lid_display)
local lid_inhibit = "flock -n \"$XDG_RUNTIME_DIR/yuos-lid.lock\" systemd-inhibit --what=handle-lid-switch:handle-power-key --who='Yu OS' --why='Yu OS handles the lid and power button' --mode=block tail --pid=\"$(pgrep -nxu \"$(id -u)\" Hyprland)\" -f /dev/null"
if os.getenv("WAYLAND_DISPLAY") and os.getenv("WAYLAND_DISPLAY") ~= "" then
    pcall(hl.exec_cmd, lid_inhibit)
else
    hl.on("hyprland.start", function()
        pcall(hl.exec_cmd, lid_inhibit)
    end)
end
hl.bind("Print", hl.dsp.exec_cmd(shell_ipc .. "screenshot capture"))
hl.bind("SUPER + SHIFT + S", hl.dsp.exec_cmd(shell_ipc .. "screenshot capture"))
hl.bind("SUPER + mouse:272", hl.dsp.window.drag(),   { mouse = true })
hl.bind("SUPER + mouse:273", hl.dsp.window.resize(), { mouse = true })
local osd_ipc = shell_ipc .. "osd show "
local function yuos_backlight_cmd(delta_pct)
    return string.format(
        [[(python3 -c 'import glob,pathlib,subprocess
d=%d
for p in sorted(map(pathlib.Path,glob.glob("/sys/class/backlight/*"))):
    mx=int((p/"max_brightness").read_text().strip()); cur=int((p/"brightness").read_text().strip())
    if mx<=0: continue
    step=max(1,round(mx*abs(d)/100)); val=max(max(1,round(mx/100)),min(mx,cur+(step if d>0 else -step)))
    r=subprocess.run(["/usr/bin/busctl","--system","call","org.freedesktop.login1","/org/freedesktop/login1/session/auto","org.freedesktop.login1.Session","SetBrightness","ssu","backlight",p.name,str(val)],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    if r.returncode!=0:
        subprocess.run(["brightnessctl","-q","-d",p.name,"set",str(val)],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)'); ]] .. osd_ipc .. "brightness >/dev/null 2>&1 &",
        delta_pct
    )
end
local vol_sound = "pw-play --media-role Notification --volume 0.72 /usr/share/yuos/sounds/volume.wav >/dev/null 2>&1 &"
-- What each system action Settings can put on a shortcut runs.
local yuos_system = {
    VolumeRaise = "(wpctl set-volume -l 1.5 @DEFAULT_AUDIO_SINK@ 5%+ && wpctl set-mute @DEFAULT_AUDIO_SINK@ 0 || amixer -q sset Master 5%+ unmute); " .. osd_ipc .. "volume >/dev/null 2>&1 & " .. vol_sound,
    VolumeLower = "(wpctl set-volume @DEFAULT_AUDIO_SINK@ 5%- || amixer -q sset Master 5%-); " .. osd_ipc .. "volume >/dev/null 2>&1 & " .. vol_sound,
    Mute = "(wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle || amixer -q sset Master toggle); " .. osd_ipc .. "volume >/dev/null 2>&1 &",
    MuteMic = "(wpctl set-mute @DEFAULT_AUDIO_SOURCE@ toggle || amixer -q sset Capture toggle); " .. osd_ipc .. "mic >/dev/null 2>&1 &",
    PlayPause = "playerctl play-pause || true",
    PlayNext = "playerctl next || true",
    PlayPrev = "playerctl previous || true",
    BrightnessUp = yuos_backlight_cmd(5),
    BrightnessDown = yuos_backlight_cmd(-5),
    KeyboardBrightnessUp = "brightnessctl -d '*kbd_backlight*' set +25% || true",
    KeyboardBrightnessDown = "brightnessctl -d '*kbd_backlight*' set 25%- || true",
    HomeFolder = "/usr/libexec/yuos-app-launch -- /usr/lib/yuos/apps/yuos-files/bin/yuos-files --gui",
    Terminal = "/usr/libexec/yuos-app-launch -- /usr/lib/yuos/apps/yuos-term/bin/yuos-term",
    Launcher = "/usr/libexec/yuos-app-launch -- /usr/bin/yuos-launcher",
    LockScreen = "loginctl lock-session",
    AppLibrary = shell_ipc .. "launchpad toggle",
    WorkspaceOverview = shell_ipc .. "overview toggle",
    Screenshot = shell_ipc .. "screenshot capture",
    Suspend = yuos_power_commands.suspend,
    PowerOff = yuos_power_commands.poweroff,
    WebBrowser = "xdg-open http://",
    InputSourceSwitch = "hyprctl switchxkblayout all next",
    ScreenReader = "f=$HOME/.config/yuos/screen-reader; if [ -e \"$f\" ]; then rm \"$f\"; systemctl --user stop yuos-screen-reader.service; "
        .. "else mkdir -p \"${f%/*}\" && touch \"$f\" && systemctl --user start yuos-screen-reader.service; fi",
    WindowSwitcher = yuos_switch_window("next"),
    WindowSwitcherPrevious = yuos_switch_window("prev"),
}
hl.bind("XF86AudioRaiseVolume",  hl.dsp.exec_cmd(yuos_system.VolumeRaise), { locked = true, repeating = true })
hl.bind("XF86AudioLowerVolume",  hl.dsp.exec_cmd(yuos_system.VolumeLower), { locked = true, repeating = true })
hl.bind("XF86AudioMute",         hl.dsp.exec_cmd(yuos_system.Mute), { locked = true })
hl.bind("XF86AudioMicMute",      hl.dsp.exec_cmd(yuos_system.MuteMic), { locked = true })
hl.bind("XF86AudioPlay",         hl.dsp.exec_cmd(yuos_system.PlayPause), { locked = true })
hl.bind("XF86AudioPause",        hl.dsp.exec_cmd("playerctl pause || true"), { locked = true })
hl.bind("XF86AudioNext",         hl.dsp.exec_cmd(yuos_system.PlayNext), { locked = true })
hl.bind("XF86AudioPrev",         hl.dsp.exec_cmd(yuos_system.PlayPrev), { locked = true })
hl.bind("XF86AudioStop",         hl.dsp.exec_cmd("playerctl stop || true"), { locked = true })
hl.bind("XF86MonBrightnessUp",   hl.dsp.exec_cmd(yuos_system.BrightnessUp), { locked = true, repeating = true })
hl.bind("XF86MonBrightnessDown", hl.dsp.exec_cmd(yuos_system.BrightnessDown), { locked = true, repeating = true })
hl.bind("XF86KbdBrightnessUp",   hl.dsp.exec_cmd(yuos_system.KeyboardBrightnessUp), { locked = true, repeating = true })
hl.bind("XF86KbdBrightnessDown", hl.dsp.exec_cmd(yuos_system.KeyboardBrightnessDown), { locked = true, repeating = true })
hl.bind("XF86KbdLightOnOff",     hl.dsp.exec_cmd("brightnessctl -d '*kbd_backlight*' set 25%+ || true"), { locked = true })
hl.bind("XF86RFKill",            hl.dsp.exec_cmd("if [ \"$(nmcli radio wifi)\" = \"enabled\" ]; then nmcli radio wifi off; else nmcli radio wifi on; fi"), { locked = true })
hl.bind("XF86WLAN",              hl.dsp.exec_cmd("if [ \"$(nmcli radio wifi)\" = \"enabled\" ]; then nmcli radio wifi off; else nmcli radio wifi on; fi"), { locked = true })
hl.bind("XF86Calculator",        hl.dsp.exec_cmd("/usr/libexec/yuos-app-launch -- /usr/local/bin/yu app yuos-calculator --gui"))
hl.bind("SUPER + Z", hl.dsp.layout("snap menu"))
hl.bind("SUPER + SHIFT + left",  hl.dsp.layout("snap left"))
hl.bind("SUPER + SHIFT + right", hl.dsp.layout("snap right"))
hl.bind("SUPER + SHIFT + up",    hl.dsp.layout("snap tl"))
hl.bind("SUPER + SHIFT + down",  hl.dsp.layout("snap bl"))
hl.bind("SUPER + CTRL + 1",      hl.dsp.layout("snap tl"))
hl.bind("SUPER + CTRL + 2",      hl.dsp.layout("snap tr"))
hl.bind("SUPER + CTRL + 3",      hl.dsp.layout("snap bl"))
hl.bind("SUPER + CTRL + 4",      hl.dsp.layout("snap br"))
for _, direction in ipairs({ "left", "right", "up", "down" }) do
    hl.bind("SUPER + " .. direction, hl.dsp.focus({ direction = direction }))
end
for workspace = 1, 9 do
    hl.bind("SUPER + " .. workspace, hl.dsp.focus({ workspace = workspace }))
    hl.bind("SUPER + SHIFT + " .. workspace, hl.dsp.window.move({ workspace = workspace }))
end

-- macOS-style multi-finger touchpad gestures & dynamic Spaces:
-- Default to a single desktop space; users add/remove spaces from Mission Control's top bar.
-- 3-finger / 4-finger horizontal swipe switches between existing spaces;
-- 3-finger / 4-finger vertical swipe scrubs Mission Control (follow-fingers fan-out / fly-back).
_G.__yuos_gestures_v9 = true

local mc_dir = (os.getenv("HOME") or "") .. "/.cache/yuos"
local mc_open_file = mc_dir .. "/mc-open"
local mc_gesture_file = mc_dir .. "/mc-gesture"
local lp_open_file = mc_dir .. "/lp-open"
local lp_gesture_file = mc_dir .. "/lp-gesture"
local mc_spaces_file = mc_dir .. "/spaces"
local mc_active_space_file = mc_dir .. "/active-space"
pcall(os.execute, "mkdir -p '" .. mc_dir .. "'")
do
    local f = io.open(mc_open_file, "w")
    if f then
        f:write("0")
        f:close()
    end
    local lf = io.open(lp_open_file, "w")
    if lf then
        lf:write("0")
        lf:close()
    end
end

local function yuos_write_active_space(ws)
    if not ws or not ws.id or ws.id < 1 then
        return
    end
    local f = io.open(mc_active_space_file, "w")
    if f then
        f:write(tostring(ws.id))
        f:close()
    end
end

yuos_write_active_space(hl.get_active_workspace())
hl.on("workspace.active", yuos_write_active_space)

local function yuos_load_spaces()
    local ids = {}
    local seen = {}
    local f = io.open(mc_spaces_file, "r")
    if f then
        local text = f:read("*a") or ""
        f:close()
        for num in string.gmatch(text, "%d+") do
            local id = tonumber(num)
            if id and id >= 1 and id <= 16 and not seen[id] then
                seen[id] = true
                table.insert(ids, id)
            end
        end
    end
    if #ids == 0 then
        ids = { 1 }
    end
    table.sort(ids)
    return ids
end

local function yuos_save_spaces(ids)
    table.sort(ids)
    local parts = {}
    for _, id in ipairs(ids) do
        table.insert(parts, tostring(id))
    end
    local f = io.open(mc_spaces_file, "w")
    if f then
        f:write(table.concat(parts, ",") .. "\n")
        f:close()
    end
end

do
    local ids = yuos_load_spaces()
    for _, id in ipairs(ids) do
        hl.workspace_rule({ workspace = tostring(id), persistent = true })
    end
    yuos_save_spaces(ids)
end

_G.yuos_add_space = function()
    local ids = yuos_load_spaces()
    if #ids >= 16 then
        return
    end
    local used = {}
    for _, id in ipairs(ids) do
        used[id] = true
    end
    for _, ws in ipairs(hl.get_workspaces() or {}) do
        if ws.id and ws.id >= 1 then
            used[ws.id] = true
        end
    end
    local next_id = 1
    while used[next_id] and next_id <= 16 do
        next_id = next_id + 1
    end
    if next_id > 16 then
        return
    end
    table.insert(ids, next_id)
    yuos_save_spaces(ids)
    hl.workspace_rule({ workspace = tostring(next_id), persistent = true })
    hl.dispatch(hl.dsp.event("yuos-mc:spaces"))
end

_G.yuos_remove_space = function(target_id)
    target_id = tonumber(target_id)
    if not target_id then
        return
    end
    local ids = yuos_load_spaces()
    local remaining = {}
    for _, id in ipairs(ids) do
        if id ~= target_id then
            table.insert(remaining, id)
        end
    end
    if #remaining == 0 then
        return
    end
    local fallback = remaining[1]
    for _, id in ipairs(remaining) do
        if id < target_id then
            fallback = id
        end
    end
    local ws = hl.get_workspace(target_id)
    if ws then
        for _, win in ipairs(ws:get_windows() or {}) do
            hl.dispatch(hl.dsp.window.move({
                workspace = fallback,
                follow = false,
                window = win,
            }))
        end
    end
    local active = hl.get_active_workspace()
    if active and active.id == target_id then
        hl.dispatch(hl.dsp.focus({ workspace = fallback }))
    end
    yuos_save_spaces(remaining)
    hl.workspace_rule({ workspace = tostring(target_id), persistent = false })
    hl.dispatch(hl.dsp.event("yuos-mc:spaces"))
end

local function yuos_mc_state()
    local f = io.open(mc_open_file, "r")
    if not f then
        return "0"
    end
    local s = f:read("*a")
    f:close()
    local ch = s and s:sub(1, 1) or "0"
    if ch == "1" or ch == "2" then
        return ch
    end
    return "0"
end

local function yuos_mc_emit(payload, write_file)
    hl.dispatch(hl.dsp.event("yuos-mc:" .. payload))
    if write_file then
        local f = io.open(mc_gesture_file, "w")
        if f then
            f:write(payload)
            f:close()
        end
    end
end

local function yuos_expose_target_class()
    local ws = hl.get_active_workspace()
    local active_win = hl.get_active_window()
    local cls = ""
    if active_win and active_win.mapped and not active_win.hidden then
        local aw_ws = active_win.workspace
        if not ws or (aw_ws and aw_ws.id == ws.id) then
            cls = active_win.class or ""
        end
    end
    if cls == "" and ws then
        local best_fh = nil
        for _, w in ipairs(ws:get_windows() or {}) do
            if w and w.mapped and not w.hidden then
                local fh = w.focus_history_id or 999999
                if not best_fh or fh < best_fh then
                    best_fh = fh
                    cls = w.class or ""
                end
            end
        end
    end
    return (cls:gsub("[\r\n:]", ""))
end

local mc_drag = { active = false, mode = "mission", sign = -1.0, base = 0.0, accum_y = 0.0, progress = 0.0, last_sent = -1.0, last_dy = 0.0, tick = 0 }
local MC_SWIPE_DIST = 140.0

local function yuos_mc_vertical_gesture()
    return {
        start = function(e)
            local state = yuos_mc_state()
            local mode, base, sign, extra
            if state == "0" then
                if e.direction == "UP" then
                    mode, base, sign = "mission", 0.0, -1.0
                elseif e.direction == "DOWN" then
                    local cls = yuos_expose_target_class()
                    if cls == "" then
                        mc_drag.active = false
                        return
                    end
                    mode, base, sign, extra = "expose", 0.0, 1.0, cls
                else
                    mc_drag.active = false
                    return
                end
            elseif state == "1" then
                if e.direction ~= "DOWN" then
                    mc_drag.active = false
                    return
                end
                mode, base, sign = "mission", 1.0, -1.0
            elseif state == "2" then
                if e.direction ~= "UP" then
                    mc_drag.active = false
                    return
                end
                mode, base, sign = "expose", 1.0, 1.0
            else
                mc_drag.active = false
                return
            end
            mc_drag.active = true
            mc_drag.mode = mode
            mc_drag.sign = sign
            mc_drag.base = base
            mc_drag.accum_y = 0.0
            mc_drag.last_dy = 0.0
            mc_drag.tick = 0
            mc_drag.progress = base >= 0.5 and 0.98 or 0.02
            mc_drag.last_sent = mc_drag.progress
            if extra and extra ~= "" then
                yuos_mc_emit(string.format("scrub:%s:%.3f:%s", mode, mc_drag.progress, extra), true)
            else
                yuos_mc_emit(string.format("scrub:%s:%.3f", mode, mc_drag.progress), true)
            end
        end,
        update = function(e)
            if not mc_drag.active then
                return
            end
            local dy = (e.delta and e.delta.y) or 0.0
            mc_drag.accum_y = mc_drag.accum_y + dy
            mc_drag.last_dy = dy
            local p = mc_drag.base + mc_drag.sign * (mc_drag.accum_y / MC_SWIPE_DIST)
            if p < 0.0 then
                p = 0.0
            elseif p > 1.0 then
                p = 1.0
            end
            mc_drag.progress = p
            if math.abs(p - mc_drag.last_sent) >= 0.012 then
                mc_drag.last_sent = p
                mc_drag.tick = mc_drag.tick + 1
                yuos_mc_emit(string.format("scrub:%s:%.3f", mc_drag.mode, p), (mc_drag.tick % 2) == 0)
            end
        end,
        finish = function(e)
            if not mc_drag.active then
                return
            end
            mc_drag.active = false
            local target_open
            if e and e.cancelled then
                target_open = (mc_drag.base >= 0.5)
            elseif mc_drag.base < 0.5 then
                target_open = (mc_drag.progress >= 0.22) or ((mc_drag.sign * mc_drag.last_dy) >= 2.5)
            else
                target_open = not ((mc_drag.progress <= 0.78) or ((mc_drag.sign * mc_drag.last_dy) <= -2.5))
            end
            yuos_mc_emit(string.format("settle:%s:%d", mc_drag.mode, target_open and 1 or 0), true)
        end,
    }
end

-- Genie minimize. The window stays where it is until the Shell's overlay shows a snapshot of it there and
-- calls yuos_genie_covered. Hiding it any earlier leaves a gap before the animation.
local yuos_genie_waiting = {}
-- Minimized windows, each with the display it was on.
local yuos_minimized_windows = {}

local function yuos_genie_enabled()
    return not yuos_shell_preferences():find('"barGenie"%s*:%s*false')
end

local function yuos_genie_event(kind, win)
    local cls = (win.class or ""):gsub(":", "_")
    local title = (win.title or ""):gsub("[\r\n]", " ")
    hl.dispatch(hl.dsp.event(string.format("yuos-genie:%s:%s:%.0f:%.0f:%.0f:%.0f:%s:%s",
        kind, win.stable_id, win.at.x, win.at.y, win.size.x, win.size.y, cls, title)))
end

local function yuos_minimize(win)
    yuos_genie_waiting[win.stable_id] = nil
    if win.workspace and win.workspace.addressable_name ~= "special:minimized" then
        yuos_minimized_windows[win.stable_id] = win.monitor and win.monitor.name
    end
    hl.dispatch(hl.dsp.window.move({ workspace = "special:minimized", follow = false, window = win }))
end

if yuos_genie_enabled() then
    -- The overlay covers the window as it leaves; fading out underneath would show around the funnel.
    hl.window_rule({
        name = "yuos-minimized",
        match = { workspace = "special:minimized" },
        no_anim = true,
    })
end

local function yuos_request_minimize(win)
    local key, ws = win.stable_id, win.workspace
    if not ws or ws.addressable_name == "special:minimized" or win.pinned or yuos_genie_waiting[key] then
        return
    end
    if not ws.visible or not yuos_genie_enabled() then
        yuos_minimize(win)
        return
    end
    local request = { window = win }
    yuos_genie_waiting[key] = request
    yuos_genie_event("min", win)
    -- Windows still minimize while the Shell is not running.
    hl.timer(function()
        if yuos_genie_waiting[key] == request then
            yuos_minimize(win)
        end
    end, { timeout = 1000, type = "oneshot" })
end

hl.on("window.minimize", function(win, minimized)
    if minimized then
        yuos_request_minimize(win)
    end
end)

_G.yuos_genie_covered = function(key)
    local request = yuos_genie_waiting[key]
    if request then
        yuos_minimize(request.window)
    end
end

hl.on("window.close", function(win)
    yuos_genie_waiting[win.stable_id] = nil
    yuos_minimized_windows[win.stable_id] = nil
end)

-- A window comes back on the display it was minimized on, or here once that display is gone.
local function yuos_restore(win)
    local display = yuos_minimized_windows[win.stable_id]
    local ws = type(display) == "string" and hl.get_active_workspace(display) or hl.get_active_workspace()
    if not ws then
        return
    end
    local target = ws.id or ws.addressable_name or ws.name
    hl.dispatch(hl.dsp.window.move({
        workspace = target,
        follow = true,
        window = win,
    }))
end
_G.yuos_restore = yuos_restore

-- App lock. The windows of a locked App stay minimized, and out of every picture of the screen, until
-- the Shell has asked for the owner's password. The Shell says which Apps are locked, by window class;
-- a file keeps that over a reload and until the Shell runs again.
local yuos_locked_file = mc_dir .. "/locked-apps"
local yuos_locked = {}
local yuos_lock_rule = hl.window_rule({
    name = "yuos-locked",
    enabled = false,
    match = { class = "" },
    workspace = "special:minimized silent",
    opacity = "0",
    no_anim = true,
    no_screen_share = true,
})

local function yuos_use_locks(classes)
    local quoted = {}
    yuos_locked = {}
    for _, class in ipairs(classes) do
        yuos_locked[class:lower()] = true
        table.insert(quoted, "\\Q" .. class .. "\\E")
    end
    hl.window_rule({ name = "yuos-locked", match = { class = "(?i)" .. table.concat(quoted, "|") } })
    yuos_lock_rule:set_enabled(#classes > 0)
end

do
    local classes = {}
    local f = io.open(yuos_locked_file, "r")
    if f then
        for class in f:lines() do
            table.insert(classes, class)
        end
        f:close()
    end
    yuos_use_locks(classes)
end

local function yuos_is_locked(win)
    return yuos_locked[(win.class or ""):lower()]
end

-- Something opened or restored this window: if its App is locked, it goes back and the Shell asks.
local function yuos_catch_locked(win)
    if not yuos_is_locked(win) then
        return
    end
    local before = hl.get_active_window()
    hl.dispatch(hl.dsp.event("yuos-lock:" .. win.class))
    hl.timer(function()
        if not win.mapped or not yuos_is_locked(win) then
            return
        end
        if before and before.mapped and hl.get_active_window() == win then
            hl.dispatch(hl.dsp.focus({ window = before }))
        end
        yuos_minimize(win)
    end, { timeout = 1, type = "oneshot" })
end

-- Locks these classes and no others, and brings the windows of an App back that was just unlocked.
_G.yuos_lock_apps = function(classes, unlocked)
    yuos_use_locks(classes)
    local f = io.open(yuos_locked_file, "w")
    if f then
        f:write(table.concat(classes, "\n"))
        f:close()
    end
    local back = {}
    for _, class in ipairs(unlocked) do
        back[class:lower()] = true
    end
    for _, win in ipairs(hl.get_windows()) do
        if yuos_is_locked(win) then
            yuos_minimize(win)
        elseif back[(win.class or ""):lower()] then
            yuos_restore(win)
        end
    end
end

hl.on("window.open", yuos_catch_locked)
hl.on("window.class", yuos_catch_locked)

hl.on("window.move_to_workspace", function(win, ws)
    if ws.addressable_name == "special:minimized" then
        yuos_minimized_windows[win.stable_id] = yuos_minimized_windows[win.stable_id] or true
        return
    end
    if yuos_minimized_windows[win.stable_id] then
        yuos_minimized_windows[win.stable_id] = nil
        yuos_genie_event("res", win)
    end
    yuos_catch_locked(win)
end)

-- Unminimize windows activated from the dock/toplevel switcher instead of leaving
-- them trapped on an open special:minimized overlay.
hl.on("window.active", function(win)
    local win_ws = win and win.workspace
    if win_ws and win_ws.addressable_name == "special:minimized" then
        yuos_restore(win)
    end
end)

-- Read user keyboard, mouse and trackpad preferences from ~/.config/cosmic/com.yuos.Comp/v1
-- with macOS-style trackpad defaults, and apply both libinput options and gestures.
local function yuos_read_file(path)
    local f = io.open(path, "r")
    if not f then
        return nil
    end
    local content = f:read("*a")
    f:close()
    return content
end

local function yuos_ron_bool(text, key, default)
    if not text then
        return default
    end
    local padded = " " .. text
    local val = padded:match("[^%w_]" .. key .. "%s*:%s*Some%(%s*(%a+)%s*%)")
        or padded:match("[^%w_]" .. key .. "%s*:%s*(%a+)")
    if val == "true" then
        return true
    elseif val == "false" then
        return false
    end
    return default
end

local function yuos_ron_num(text, key, default)
    if not text then
        return default
    end
    local padded = " " .. text
    local val = padded:match("[^%w_]" .. key .. "%s*:%s*Some%(%s*([%+%-]?%d+%.?%d*)%s*%)")
        or padded:match("[^%w_]" .. key .. "%s*:%s*([%+%-]?%d+%.?%d*)")
    local num = tonumber(val)
    return num or default
end

local function yuos_ron_ident(text, key, default)
    if not text then
        return default
    end
    local padded = " " .. text
    local val = padded:match("[^%w_]" .. key .. "%s*:%s*Some%(%s*([%a%d_]+)%s*%)")
        or padded:match("[^%w_]" .. key .. "%s*:%s*([%a%d_]+)")
    return val or default
end

local function yuos_ron_string(text, key)
    local padded = " " .. (text or "")
    return padded:match("[^%w_]" .. key .. '%s*:%s*Some%(%s*"([^"]*)"%s*%)')
        or padded:match("[^%w_]" .. key .. '%s*:%s*"([^"]*)"')
        or ""
end

local function yuos_clamp(v, lo, hi)
    if v < lo then
        return lo
    elseif v > hi then
        return hi
    end
    return v
end

local function yuos_is_touchpad_name(name)
    if not name then
        return false
    end
    local lc = string.lower(name)
    return lc:find("touchpad", 1, true) ~= nil
        or lc:find("trackpad", 1, true) ~= nil
        or lc:find("synaptics", 1, true) ~= nil
        or lc:find("bcm5974", 1, true) ~= nil
        or (lc:find("elan", 1, true) ~= nil and lc:find("mouse", 1, true) == nil)
end

local function yuos_lp_is_open()
    local f = io.open(lp_open_file, "r")
    if not f then
        return false
    end
    local s = f:read("*a")
    f:close()
    return s and s:sub(1, 1) == "1"
end

local function yuos_lp_emit(payload, write_file)
    hl.dispatch(hl.dsp.event("yuos-lp:" .. payload))
    if write_file then
        local f = io.open(lp_gesture_file, "w")
        if f then
            f:write(payload)
            f:close()
        end
    end
end

local lp_pinch = { active = false, base = 0.0, progress = 0.0, last_sent = -1.0, last_scale = 1.0, last_ds = 0.0, tick = 0 }

-- Hyprland classifies fingers moving together (scale < 1.0) as PINCH_OUT and spreading apart
-- (scale > 1.0) as PINCH_IN. Match classic macOS Launchpad: pinch inward to open, spread to close.
local function yuos_launchpad_pinch_gesture()
    return {
        start = function(e)
            local opened = yuos_lp_is_open()
            local scale = (e and e.scale) or 1.0
            local dir = e and e.direction or ""
            if not opened then
                if dir ~= "PINCH_OUT" and scale >= 1.0 then
                    lp_pinch.active = false
                    return
                end
                lp_pinch.base = 0.0
                lp_pinch.progress = yuos_clamp((1.0 - scale) / 0.36, 0.03, 1.0)
            else
                if dir ~= "PINCH_IN" and scale <= 1.0 then
                    lp_pinch.active = false
                    return
                end
                lp_pinch.base = 1.0
                lp_pinch.progress = yuos_clamp(1.0 - (scale - 1.0) / 0.42, 0.0, 0.97)
            end
            lp_pinch.active = true
            lp_pinch.last_scale = scale
            lp_pinch.last_ds = 0.0
            lp_pinch.last_sent = lp_pinch.progress
            lp_pinch.tick = 0
            yuos_lp_emit(string.format("scrub:%.3f", lp_pinch.progress), true)
        end,
        update = function(e)
            if not lp_pinch.active then
                return
            end
            local scale = (e and e.scale) or lp_pinch.last_scale
            lp_pinch.last_ds = scale - lp_pinch.last_scale
            lp_pinch.last_scale = scale
            local p
            if lp_pinch.base < 0.5 then
                p = yuos_clamp((1.0 - scale) / 0.36, 0.0, 1.0)
            else
                p = yuos_clamp(1.0 - (scale - 1.0) / 0.42, 0.0, 1.0)
            end
            lp_pinch.progress = p
            if math.abs(p - lp_pinch.last_sent) >= 0.012 then
                lp_pinch.last_sent = p
                lp_pinch.tick = lp_pinch.tick + 1
                yuos_lp_emit(string.format("scrub:%.3f", p), (lp_pinch.tick % 2) == 0)
            end
        end,
        finish = function(e)
            if not lp_pinch.active then
                return
            end
            lp_pinch.active = false
            local target_open
            if e and e.cancelled then
                target_open = (lp_pinch.base >= 0.5)
            elseif lp_pinch.base < 0.5 then
                target_open = (lp_pinch.progress >= 0.22) or (lp_pinch.last_ds <= -0.012)
            else
                target_open = not ((lp_pinch.progress <= 0.78) or (lp_pinch.last_ds >= 0.012))
            end
            yuos_lp_emit(target_open and "settle:1" or "settle:0", true)
        end,
    }
end

-- Keyboard and window focus choices Settings saved. A choice never made there
-- keeps the value already configured.
local function yuos_apply_keyboard_and_focus(comp_dir)
    local input, general, cursor = {}, {}, {}
    local xkb = yuos_read_file(comp_dir .. "/xkb_config")
    if xkb then
        local layout = yuos_ron_string(xkb, "layout")
        local options = yuos_ron_string(xkb, "options")
        if layout ~= "" then
            input.kb_layout = layout
            input.kb_variant = yuos_ron_string(xkb, "variant")
            input.kb_model = yuos_ron_string(xkb, "model")
        end
        -- Settings has no shortcut for changing between several layouts.
        if layout:find(",", 1, true) and not options:find("grp:", 1, true) then
            options = (options ~= "" and options .. "," or "") .. "grp:alt_shift_toggle"
        end
        input.kb_options = options
        input.repeat_delay = yuos_clamp(yuos_ron_num(xkb, "repeat_delay", 600), 1, 2000)
        input.repeat_rate = yuos_clamp(yuos_ron_num(xkb, "repeat_rate", 25), 1, 200)
    end
    local numlock = yuos_read_file(comp_dir .. "/keyboard_config")
    if numlock then
        input.numlock_by_default = yuos_ron_ident(numlock, "numlock_state", "BootOff") == "BootOn"
    end
    local follow = yuos_read_file(comp_dir .. "/focus_follows_cursor")
    if follow then
        input.follow_mouse = follow:find("true", 1, true) and 1 or 2
    end
    local warp = yuos_read_file(comp_dir .. "/cursor_follows_focus")
    if warp then
        cursor.no_warps = not warp:find("true", 1, true)
    end
    local snap = tonumber(yuos_read_file(comp_dir .. "/edge_snap_threshold") or "")
    if snap then
        general.snap = { enabled = snap > 0 }
    end
    local hint = yuos_read_file(comp_dir .. "/active_hint")
    if hint then
        general.col = { active_border = hint:find("true", 1, true) and "rgba(00000060)" or "rgba(00000010)" }
    end
    hl.config({ input = input, general = general, cursor = cursor })
end

-- Magnifier, color filter and older-app scaling from Settings.
local yuos_zoom_step = 0.5
local function yuos_zoom_by(delta)
    return function()
        local factor = tonumber(hl.get_config("cursor.zoom_factor")) or 1
        hl.config({ cursor = { zoom_factor = yuos_clamp(factor + delta * yuos_zoom_step, 1, 50) } })
    end
end

-- Color-blindness filters move the contrast an eye cannot see into colors it can.
local yuos_color_filters = {
    Greyscale = "c.rgb = vec3(dot(c.rgb, vec3(0.2126, 0.7152, 0.0722)));",
    Protanopia = "c.rgb = daltonize(c.rgb, 0);",
    Deuteranopia = "c.rgb = daltonize(c.rgb, 1);",
    Tritanopia = "c.rgb = daltonize(c.rgb, 2);",
}
local yuos_screen_shader = [[#version 300 es
precision highp float;
in vec2 v_texcoord;
layout(location = 0) out vec4 fragColor;
uniform sampler2D tex;
vec3 daltonize(vec3 c, int kind) {
    float l = dot(c, vec3(17.8824, 43.5161, 4.11935));
    float m = dot(c, vec3(3.45565, 27.1554, 3.86714));
    float s = dot(c, vec3(0.0299566, 0.184309, 1.46709));
    if (kind == 0) l = 2.02344 * m - 2.52581 * s;
    else if (kind == 1) m = 0.494207 * l + 1.24827 * s;
    else s = -0.395913 * l + 0.801109 * m;
    vec3 lms = vec3(l, m, s);
    vec3 e = c - vec3(
        dot(lms, vec3(0.0809444479, -0.130504409, 0.116721066)),
        dot(lms, vec3(-0.0102485335, 0.0540193266, -0.113614708)),
        dot(lms, vec3(-0.000365296938, -0.00412161469, 0.693511405)));
    vec3 shift = kind == 2 ? vec3(e.r + 0.7 * e.b, e.g + 0.7 * e.b, 0.0)
                           : vec3(0.0, 0.7 * e.r + e.g, 0.7 * e.r + e.b);
    return clamp(c + shift, 0.0, 1.0);
}
void main() {
    vec4 c = texture(tex, v_texcoord);
    %s
    fragColor = c;
}
]]

local function yuos_is_on(path)
    return (yuos_read_file(path) or ""):find("true", 1, true) ~= nil
end

-- One shader holds the color filter, inversion and night light together.
local yuos_night_tints = { "1.0, 0.93, 0.85", "1.0, 0.85, 0.70", "1.0, 0.76, 0.54", "1.0, 0.66, 0.38" }
local yuos_applied_shader
local function yuos_apply_screen_shader()
    local home = os.getenv("HOME") or ""
    local comp_dir = home .. "/.config/cosmic/com.yuos.Comp/v1"
    local name = ""
    local body = ""
    if yuos_is_on(comp_dir .. "/screen_filter_active") then
        name = (yuos_read_file(comp_dir .. "/screen_filter") or ""):match("%a+") or "Greyscale"
        body = yuos_color_filters[name] or ""
    end
    if yuos_is_on(comp_dir .. "/screen_inverted") then
        name = name .. "-inverted"
        body = body .. " c.rgb = vec3(c.a) - c.rgb;"
    end
    local night = yuos_read_file(home .. "/.config/hypr/yuos-night-light.json") or ""
    local mode = night:match('"mode"%s*:%s*"(%a+)"')
    local hour = tonumber(os.date("%H"))
    if mode == "on" or (mode == "schedule" and (hour >= 19 or hour < 7)) then
        local warmth = tonumber(night:match('"warmth"%s*:%s*(%d+)')) or 1
        name = name .. "-night" .. warmth
        body = body .. " c.rgb *= vec3(" .. (yuos_night_tints[warmth + 1] or yuos_night_tints[2]) .. ");"
    end
    if name == yuos_applied_shader then
        return
    end
    yuos_applied_shader = name
    local shader = ""
    if body ~= "" then
        shader = (os.getenv("XDG_RUNTIME_DIR") or "/tmp") .. "/yuos-screen-" .. name .. ".frag"
        local f = io.open(shader, "w")
        if f then
            f:write((yuos_screen_shader:gsub("%%s", body)))
            f:close()
        else
            shader = ""
        end
    end
    hl.config({ decoration = { screen_shader = shader } })
end

local function yuos_apply_screen_preferences(comp_dir)
    local zoom = yuos_read_file(comp_dir .. "/accessibility_zoom")
    if (os.getenv("WAYLAND_DISPLAY") or "") == "" and (zoom or yuos_read_file(comp_dir .. "/magnifier_enabled")) then
        local f = io.open(comp_dir .. "/magnifier_enabled", "w")
        if f then
            f:write(tostring(yuos_ron_bool(zoom, "start_on_login", false)))
            f:close()
        end
    end
    yuos_zoom_step = yuos_clamp(yuos_ron_num(zoom, "increment", 50), 5, 1000) / 100
    local view = yuos_ron_ident(zoom, "view_moves", "Continuously")
    local cursor = {
        zoom_factor = yuos_is_on(comp_dir .. "/magnifier_enabled") and 1 + yuos_zoom_step or 1,
        zoom_detached_camera = view == "OnEdge",
        zoom_rigid = view == "Centered",
    }
    hl.unbind("SUPER + mouse_up")
    hl.unbind("SUPER + mouse_down")
    if yuos_ron_bool(zoom, "enable_mouse_zoom_shortcuts", true) then
        hl.bind("SUPER + mouse_up", yuos_zoom_by(1))
        hl.bind("SUPER + mouse_down", yuos_zoom_by(-1))
    end

    local config = { cursor = cursor }
    local descale = yuos_read_file(comp_dir .. "/descale_xwayland")
    if descale then
        config.xwayland = { force_zero_scaling = not descale:find("false", 1, true) }
    end
    hl.config(config)
    yuos_apply_screen_shader()
end

-- Shortcuts from Settings > Keyboard, applied over the built-in ones above.
local yuos_directions = { Left = "left", Right = "right", Up = "up", Down = "down" }
local yuos_snap_sides = { Left = "left", Right = "right", Up = "tl", Down = "bl" }

local function yuos_neighbor_space(which)
    local ids = yuos_load_spaces()
    if which == "Last" then
        return ids[#ids]
    end
    local comp_dir = (os.getenv("HOME") or "") .. "/.config/cosmic/com.yuos.Comp/v1"
    local wrap = yuos_ron_bool(yuos_read_file(comp_dir .. "/workspaces"), "workspace_wraparound", false)
    local active = hl.get_active_workspace()
    for i, id in ipairs(ids) do
        if active and id == active.id then
            local target = i + (which == "Next" and 1 or -1)
            if wrap then
                target = (target - 1) % #ids + 1
            end
            return ids[target]
        end
    end
    return nil
end

-- Returns what a saved action binds to and its bind options, or nil when it does nothing here.
local function yuos_shortcut_action(action)
    local name, arg = action:match("^(%a+)%s*%(%s*(.-)%s*%)$")
    name = name or action:match("^%a+")
    local simple = {
        Close = hl.dsp.window.close,
        Fullscreen = hl.dsp.window.fullscreen,
        ToggleSticky = hl.dsp.window.pin,
        ToggleWindowFloating = hl.dsp.window.float,
    }
    if name == "Spawn" then
        return hl.dsp.exec_cmd((arg:gsub('^"', ""):gsub('"$', ""):gsub("\\(.)", "%1")))
    elseif name == "System" then
        local run = yuos_system[arg]
        local held = arg:find("Volume") or arg:find("Brightness")
        local media = held or arg:find("^Mute") or arg:find("^Play")
        return type(run) == "string" and hl.dsp.exec_cmd(run) or run,
            { locked = media ~= nil, repeating = held ~= nil }
    elseif simple[name] then
        return simple[name]()
    elseif name == "Maximize" then
        return hl.dsp.window.fullscreen({ mode = "maximized" })
    elseif name == "Minimize" then
        return function()
            local win = hl.get_active_window()
            if win then
                yuos_request_minimize(win)
            end
        end
    elseif name == "ZoomIn" or name == "ZoomOut" then
        return yuos_zoom_by(name == "ZoomIn" and 1 or -1), { repeating = true }
    elseif name == "Resizing" then
        local step = arg == "Outwards" and 40 or -40
        return hl.dsp.window.resize({ x = step, y = step, relative = true }), { repeating = true }
    elseif name == "Focus" and yuos_directions[arg] then
        return hl.dsp.focus({ direction = yuos_directions[arg] })
    elseif name == "Move" and yuos_snap_sides[arg] then
        return hl.dsp.layout("snap " .. yuos_snap_sides[arg])
    elseif name == "SwitchOutput" and yuos_directions[arg] then
        return hl.dsp.focus({ monitor = yuos_directions[arg]:sub(1, 1) })
    elseif name == "Workspace" and tonumber(arg) then
        return hl.dsp.focus({ workspace = tonumber(arg) })
    end
    local verb, target = (name or ""):match("^(%a+)To(%a+)$")
    if verb == "Move" or verb == "Send" then
        local follow = verb == "Move"
        if target == "Workspace" and tonumber(arg) then
            return hl.dsp.window.move({ workspace = tonumber(arg), follow = follow })
        elseif target == "Output" and yuos_directions[arg] then
            return hl.dsp.window.move({ monitor = yuos_directions[arg]:sub(1, 1), follow = follow })
        end
        local which = target:match("^(%a+)Workspace$")
        return which and function()
            local id = yuos_neighbor_space(which)
            if id then
                hl.dispatch(hl.dsp.window.move({ workspace = id, follow = follow }))
            end
        end
    end
    local which = (name or ""):match("^(%a+)Workspace$")
    return which and function()
        local id = yuos_neighbor_space(which)
        if id then
            hl.dispatch(hl.dsp.focus({ workspace = id }))
        end
    end
end

-- Splits a saved `{ (binding): Action, ... }` map into its pairs.
local function yuos_ron_pairs(text)
    local pairs_found = {}
    local depth, start, key, quoted = 0, nil, nil, false
    local i = 1
    while i <= #text do
        local c = text:sub(i, i)
        if quoted then
            if c == "\\" then
                i = i + 1
            elseif c == '"' then
                quoted = false
            end
        elseif c == '"' then
            quoted = true
        elseif c:find("[%(%[{]") then
            depth = depth + 1
            if depth == 1 then
                start = i + 1
            end
        elseif depth == 1 and c == ":" then
            key, start = text:sub(start, i - 1), i + 1
        elseif depth == 1 and (c == "," or c == "}") then
            if key then
                table.insert(pairs_found, { key, (text:sub(start, i - 1):match("^%s*(.-)%s*$")) })
            end
            key, start = nil, i + 1
        end
        if not quoted and c:find("[%)%]}]") then
            depth = depth - 1
        end
        i = i + 1
    end
    return pairs_found
end

local function yuos_apply_shortcuts(path)
    _G.__yuos_super_tap = nil
    for _, entry in ipairs(yuos_ron_pairs(yuos_read_file(path) or "")) do
        local binding, action = entry[1], entry[2]
        local held = binding:match("modifiers%s*:%s*%[(.-)%]") or ""
        local mods = {}
        for _, mod in ipairs({ "Super", "Ctrl", "Alt", "Shift" }) do
            if held:find(mod, 1, true) then
                table.insert(mods, mod:upper())
            end
        end
        local key = yuos_ron_string(binding, "key")
        local keycode = yuos_ron_num(binding, "keycode")
        if key == "ISO_Left_Tab" then
            key = "Tab"
        elseif key == "" and keycode then
            key = string.format("code:%d", keycode)
        end
        local run, options = yuos_shortcut_action(action)
        if key ~= "" then
            table.insert(mods, key)
            local keys = table.concat(mods, " + ")
            hl.unbind(keys)
            if run then
                hl.bind(keys, run, options or {})
            end
        elseif #mods == 1 and mods[1] == "SUPER" then
            _G.__yuos_super_tap = yuos_system[action:match("^System%((%a+)%)$")]
        end
    end
end

hl.bind("SUPER + CTRL + right", yuos_shortcut_action("NextWorkspace"))
hl.bind("SUPER + CTRL + left", yuos_shortcut_action("PreviousWorkspace"))
hl.bind("SUPER + equal", yuos_zoom_by(1), { repeating = true })
hl.bind("SUPER + minus", yuos_zoom_by(-1), { repeating = true })

-- Super pressed and released on its own.
hl.on("input.keyboard.key", function(keycode, time_ms, state)
    local is_super = keycode == 133 or keycode == 134
    if state == 1 then
        _G.__yuos_super_down = is_super and time_ms or nil
    elseif state == 0 and is_super then
        local down = _G.__yuos_super_down
        _G.__yuos_super_down = nil
        if down and time_ms - down < 400 and _G.__yuos_super_tap then
            hl.exec_cmd(_G.__yuos_super_tap)
        end
    end
end)

local function yuos_apply_input_preferences()
    local home = os.getenv("HOME") or ""
    local comp_dir = home .. "/.config/cosmic/com.yuos.Comp/v1"
    local mouse_raw = yuos_read_file(comp_dir .. "/input_default")
    local tp_raw = yuos_read_file(comp_dir .. "/input_touchpad")
    local gest_raw = yuos_read_file(comp_dir .. "/touchpad_gestures")
    yuos_apply_keyboard_and_focus(comp_dir)
    yuos_apply_screen_preferences(comp_dir)
    yuos_apply_shortcuts(home .. "/.config/cosmic/com.yuos.Settings.Shortcuts/v1/custom")

    local m_speed = yuos_clamp(yuos_ron_num(mouse_raw, "speed", 0.0), -1.0, 1.0)
    local m_accel = yuos_ron_ident(mouse_raw, "profile", "Adaptive") == "Flat" and "flat" or "adaptive"
    local m_left = yuos_ron_bool(mouse_raw, "left_handed", false)
    local m_natural = yuos_ron_bool(mouse_raw, "natural_scroll", false)
    local m_scroll = yuos_clamp(yuos_ron_num(mouse_raw, "scroll_factor", 1.0), 0.1, 10.0)

    local tp_speed = yuos_clamp(yuos_ron_num(tp_raw, "speed", 0.0), -1.0, 1.0)
    local tp_accel = yuos_ron_ident(tp_raw, "profile", "Adaptive") == "Flat" and "flat" or "adaptive"
    local tp_left = yuos_ron_bool(tp_raw, "left_handed", false)
    local tp_clickfinger = yuos_ron_ident(tp_raw, "click_method", "Clickfinger") ~= "ButtonAreas"
    local tp_tap = yuos_ron_bool(tp_raw, "enabled", true)
    local tp_tap_map = yuos_ron_ident(tp_raw, "button_map", "LeftRightMiddle") == "LeftMiddleRight" and "lmr" or "lrm"
    local tp_tap_drag = yuos_ron_bool(tp_raw, "drag", true)
    local tp_drag_lock = yuos_ron_bool(tp_raw, "drag_lock", false) and 1 or 0
    local tp_natural = yuos_ron_bool(tp_raw, "natural_scroll", true)
    local tp_dwt = yuos_ron_bool(tp_raw, "disable_while_typing", true)
    local tp_scroll = yuos_clamp(yuos_ron_num(tp_raw, "scroll_factor", 1.0), 0.03, 32.0)
    local tp_scroll_method_raw = yuos_ron_ident(tp_raw, "method", "TwoFinger")
    local tp_scroll_method = tp_scroll_method_raw == "Edge" and "edge"
        or (tp_scroll_method_raw == "NoScroll" and "no_scroll" or "2fg")

    local drag_3fg = yuos_ron_bool(gest_raw, "drag_3fg", false)
    local switch_spaces = yuos_ron_ident(gest_raw, "switch_spaces", "Both")
    local mission_control = yuos_ron_ident(gest_raw, "mission_control", "Both")
    local launcher_pinch = yuos_ron_bool(gest_raw, "launcher_pinch", true)

    hl.config({
        input = {
            sensitivity = m_speed,
            accel_profile = m_accel,
            left_handed = m_left,
            natural_scroll = m_natural,
            scroll_factor = m_scroll,
            touchpad = {
                clickfinger_behavior = tp_clickfinger,
                tap_to_click = tp_tap,
                tap_button_map = tp_tap_map,
                tap_and_drag = tp_tap_drag,
                drag_lock = tp_drag_lock,
                natural_scroll = tp_natural,
                disable_while_typing = tp_dwt,
                scroll_factor = tp_scroll,
                drag_3fg = drag_3fg and 1 or 0,
            },
        },
        gestures = {
            workspace_swipe_invert = tp_natural,
        },
    })

    local function apply_tp_devices()
        for _, dev in ipairs(hl.get_devices() or {}) do
            if dev and dev.type == "pointer" and yuos_is_touchpad_name(dev.name) then
                hl.device({
                    name = dev.name,
                    sensitivity = tp_speed,
                    accel_profile = tp_accel,
                    left_handed = tp_left,
                    scroll_method = tp_scroll_method,
                })
            end
        end
    end
    apply_tp_devices()
    if not _G.__yuos_tp_dev_hooked then
        _G.__yuos_tp_dev_hooked = true
        hl.on("hyprland.start", apply_tp_devices)
    end

    -- When Three-Finger Drag is active, yield 3-finger swipes so libinput can drag cleanly.
    local horiz_3 = (not drag_3fg) and (switch_spaces == "Three" or switch_spaces == "Both")
    local horiz_4 = (switch_spaces == "Four" or switch_spaces == "Both") or (drag_3fg and switch_spaces == "Three")
    local vert_3 = (not drag_3fg) and (mission_control == "Three" or mission_control == "Both")
    local vert_4 = (mission_control == "Four" or mission_control == "Both") or (drag_3fg and mission_control == "Three")

    if horiz_3 then
        hl.gesture({ fingers = 3, direction = "horizontal", action = "workspace", scale = 1.0 })
    end
    if horiz_4 then
        hl.gesture({ fingers = 4, direction = "horizontal", action = "workspace", scale = 1.0 })
    end
    if vert_3 then
        hl.gesture({ fingers = 3, direction = "vertical", action = yuos_mc_vertical_gesture() })
    end
    if vert_4 then
        hl.gesture({ fingers = 4, direction = "vertical", action = yuos_mc_vertical_gesture() })
    end
    if launcher_pinch then
        hl.gesture({ fingers = 3, direction = "pinch", action = yuos_launchpad_pinch_gesture() })
        hl.gesture({ fingers = 4, direction = "pinch", action = yuos_launchpad_pinch_gesture() })
        hl.gesture({ fingers = 5, direction = "pinch", action = yuos_launchpad_pinch_gesture() })
    end
end

_G.__yuos_trackpad_v10 = true
_G.__yuos_expose_v11 = true
_G.__yuos_launchpad_v12 = true
_G.yuos_apply_input_preferences = yuos_apply_input_preferences

if not _G.__yuos_user_hyprland_loading then
    local home = os.getenv("HOME")
    if home and home ~= "" then
        local user_cfg = home .. "/.config/hypr/hyprland.lua"
        local f = io.open(user_cfg, "r")
        if f then
            f:close()
            _G.__yuos_user_hyprland_loading = true
            pcall(dofile, user_cfg)
            _G.__yuos_user_hyprland_loading = false
        end
    end
end

yuos_apply_input_preferences()
-- Replaces the callback that Settings' generated night light script polls.
_G.yuos_night_light = yuos_apply_screen_shader
local function yuos_poll_night_light()
    hl.timer(yuos_apply_screen_shader, { timeout = 60000, type = "repeat" })
end
if (os.getenv("WAYLAND_DISPLAY") or "") == "" then
    hl.on("hyprland.start", yuos_poll_night_light)
else
    yuos_poll_night_light()
end
_G.__yuos_etc_hyprland_loading = false
