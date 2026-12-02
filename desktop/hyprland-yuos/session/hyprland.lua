if _G.__yuos_etc_hyprland_loading then
    return
end
_G.__yuos_etc_hyprland_loading = true

hl.monitor({ output = "", mode = "preferred", position = "auto", scale = "auto" })

hl.config({
    general = {
        gaps_in = 6,
        gaps_out = 12,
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
            enabled = true,
            range = 18,
            render_power = 3,
            color = "rgba(00000022)",
            color_inactive = "rgba(00000012)",
        },
        blur = {
            enabled = true,
            xray = true,
            size = 8,
            passes = 3,
            vibrancy = 0.22,
        },
    },
    cursor = {
        no_warps = true,
    },
    binds = {
        hide_special_on_workspace_change = true,
    },
    gestures = {
        workspace_swipe_distance = 300,
        workspace_swipe_invert = true,
        workspace_swipe_create_new = true,
    },
    debug = {
        suppress_errors = true,
    },
    misc = {
        disable_hyprland_logo = true,
        disable_splash_rendering = true,
        -- The Yu OS supervisor owns compositor lifetime and the OS owns dialogs.
        disable_watchdog_warning = true,
        disable_hyprland_guiutils_check = true,
        disable_xdg_env_checks = true,
    },
})

hl.curve("yuos-ease", { type = "bezier", points = { {0.22, 1}, {0.36, 1} } })

hl.animation({ leaf = "windowsIn",   enabled = true, speed = 1.6, bezier = "yuos-ease", style = "popin 96%" })
hl.animation({ leaf = "windowsOut",  enabled = true, speed = 1.6, bezier = "yuos-ease", style = "popin 96%" })
hl.animation({ leaf = "fadeIn",      enabled = true, speed = 1.6, bezier = "yuos-ease" })
hl.animation({ leaf = "fadeOut",     enabled = true, speed = 1.6, bezier = "yuos-ease" })
hl.animation({ leaf = "windowsMove", enabled = true, speed = 1.4, bezier = "yuos-ease" })

hl.animation({ leaf = "workspacesIn",  enabled = true, speed = 1.8, bezier = "yuos-ease", style = "slidefade 12%" })
hl.animation({ leaf = "workspacesOut", enabled = true, speed = 1.8, bezier = "yuos-ease", style = "slidefade 12%" })

-- QuietMenu.qml already fades and slides the menu on open and close.
hl.layer_rule({
    name = "yuos-top-menu",
    match = { namespace = "^caelestia-yuos-top-menu$" },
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

hl.bind("SUPER + Q", hl.dsp.window.close())
hl.bind("ALT + F4",  hl.dsp.window.close())
hl.bind("ALT + Tab", hl.dsp.window.cycle_next())
hl.bind("ALT + SHIFT + Tab", hl.dsp.window.cycle_next({ next = false }))
hl.bind("SUPER + F", hl.dsp.window.fullscreen())
hl.bind("SUPER + L", hl.dsp.exec_cmd("loginctl lock-session"))
hl.bind("SUPER + E", hl.dsp.exec_cmd("/usr/lib/yuos/apps/yuos-files/bin/yuos-files --gui"))
hl.bind("SUPER + T", hl.dsp.exec_cmd("/usr/lib/yuos/apps/yuos-term/bin/yuos-term"))
hl.bind("SUPER + Return", hl.dsp.exec_cmd("/usr/lib/yuos/apps/yuos-term/bin/yuos-term"))
hl.bind("SUPER + I", hl.dsp.exec_cmd("/usr/lib/yuos/apps/yuos-settings/bin/yuos-settings --gui"))
hl.bind("SUPER + Space", hl.dsp.exec_cmd("/usr/lib/yuos/apps/yuos-launcher/bin/yuos-launcher --gui"))
hl.bind("Print", hl.dsp.exec_cmd("/usr/lib/yuos/apps/yuos-screenshot/bin/yuos-screenshot"))
hl.bind("SUPER + SHIFT + S", hl.dsp.exec_cmd("/usr/lib/yuos/apps/yuos-screenshot/bin/yuos-screenshot"))
hl.bind("SUPER + mouse:272", hl.dsp.window.drag(),   { mouse = true })
hl.bind("SUPER + mouse:273", hl.dsp.window.resize(), { mouse = true })
hl.bind("XF86AudioRaiseVolume",  hl.dsp.exec_cmd("wpctl set-volume -l 1.5 @DEFAULT_AUDIO_SINK@ 5%+ && wpctl set-mute @DEFAULT_AUDIO_SINK@ 0 || amixer -q sset Master 5%+ unmute"))
hl.bind("XF86AudioLowerVolume",  hl.dsp.exec_cmd("wpctl set-volume @DEFAULT_AUDIO_SINK@ 5%- || amixer -q sset Master 5%-"))
hl.bind("XF86AudioMute",         hl.dsp.exec_cmd("wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle || amixer -q sset Master toggle"))
hl.bind("XF86AudioMicMute",      hl.dsp.exec_cmd("wpctl set-mute @DEFAULT_AUDIO_SOURCE@ toggle || amixer -q sset Capture toggle"))
hl.bind("XF86AudioPlay",         hl.dsp.exec_cmd("playerctl play-pause || true"))
hl.bind("XF86AudioPause",        hl.dsp.exec_cmd("playerctl pause || true"))
hl.bind("XF86AudioNext",         hl.dsp.exec_cmd("playerctl next || true"))
hl.bind("XF86AudioPrev",         hl.dsp.exec_cmd("playerctl previous || true"))
hl.bind("XF86AudioStop",         hl.dsp.exec_cmd("playerctl stop || true"))
hl.bind("XF86MonBrightnessUp",   hl.dsp.exec_cmd("brightnessctl set +5% || python3 -c \"import glob,pathlib; [p.write_text(str(min(int((p.parent/'max_brightness').read_text()), int(p.read_text())+max(1,int((p.parent/'max_brightness').read_text())//20)))) for p in map(pathlib.Path,glob.glob('/sys/class/backlight/*/brightness'))]\""))
hl.bind("XF86MonBrightnessDown", hl.dsp.exec_cmd("brightnessctl set 5%- || python3 -c \"import glob,pathlib; [p.write_text(str(max(1, int(p.read_text())-max(1,int((p.parent/'max_brightness').read_text())//20)))) for p in map(pathlib.Path,glob.glob('/sys/class/backlight/*/brightness'))]\""))
hl.bind("XF86KbdBrightnessUp",   hl.dsp.exec_cmd("brightnessctl -d '*kbd_backlight*' set +25% || true"))
hl.bind("XF86KbdBrightnessDown", hl.dsp.exec_cmd("brightnessctl -d '*kbd_backlight*' set 25%- || true"))
hl.bind("XF86RFKill",            hl.dsp.exec_cmd("if [ \"$(nmcli radio wifi)\" = \"enabled\" ]; then nmcli radio wifi off; else nmcli radio wifi on; fi"))
hl.bind("XF86WLAN",              hl.dsp.exec_cmd("if [ \"$(nmcli radio wifi)\" = \"enabled\" ]; then nmcli radio wifi off; else nmcli radio wifi on; fi"))
hl.bind("XF86Calculator",        hl.dsp.exec_cmd("gnome-calculator || true"))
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

-- macOS-style multi-finger touchpad gestures:
-- 3-finger / 4-finger horizontal swipe switches workspaces;
-- 3-finger / 4-finger swipe up minimizes all windows on the active workspace (show desktop);
-- 3-finger / 4-finger swipe down restores minimized windows back to the active workspace.
_G.__yuos_minimized_by_ws = _G.__yuos_minimized_by_ws or {}
_G.__yuos_gestures_v2 = true

local function yuos_minimize_active_workspace()
    local ws = hl.get_active_workspace()
    if not ws then
        return
    end
    local mon = hl.get_active_monitor()
    local special = hl.get_active_special_workspace()
    if special and special.addressable_name == "special:minimized" and mon then
        mon:set_special_workspace(nil)
    end
    local wins = ws:get_windows()
    if not wins or #wins == 0 then
        return
    end
    local ws_key = tostring(ws.id or ws.name or "default")
    local saved = _G.__yuos_minimized_by_ws[ws_key] or {}
    for _, win in ipairs(wins) do
        table.insert(saved, win)
        hl.dispatch(hl.dsp.window.move({
            workspace = "special:minimized",
            follow = false,
            window = win,
        }))
    end
    _G.__yuos_minimized_by_ws[ws_key] = saved
end

local function yuos_restore_active_workspace()
    local ws = hl.get_active_workspace()
    if not ws then
        return
    end
    local ws_key = tostring(ws.id or ws.name or "default")
    local target = ws.id or ws.addressable_name or ws.name
    local to_restore = {}
    local saved = _G.__yuos_minimized_by_ws[ws_key]
    if saved and #saved > 0 then
        _G.__yuos_minimized_by_ws[ws_key] = {}
        for _, win in ipairs(saved) do
            local ok, wws = pcall(function() return win.workspace end)
            if ok and wws and wws.addressable_name == "special:minimized" then
                table.insert(to_restore, win)
            end
        end
    end
    if #to_restore == 0 then
        local special = hl.get_workspace("special:minimized")
        if special then
            to_restore = special:get_windows() or {}
        end
    end
    for i, win in ipairs(to_restore) do
        hl.dispatch(hl.dsp.window.move({
            workspace = target,
            follow = (i == #to_restore),
            window = win,
        }))
    end
    local mon = hl.get_active_monitor()
    local special = hl.get_active_special_workspace()
    if special and special.addressable_name == "special:minimized" and mon then
        mon:set_special_workspace(nil)
    end
end

-- Unminimize windows activated from the dock/toplevel switcher instead of leaving
-- them trapped on an open special:minimized overlay.
hl.on("window.active", function(win)
    if not win then
        return
    end
    local win_ws = win.workspace
    if not win_ws or win_ws.addressable_name ~= "special:minimized" then
        return
    end
    local ws = hl.get_active_workspace()
    if not ws then
        return
    end
    local target = ws.id or ws.addressable_name or ws.name
    hl.dispatch(hl.dsp.window.move({
        workspace = target,
        follow = true,
        window = win,
    }))
end)

hl.gesture({ fingers = 3, direction = "horizontal", action = "workspace" })
hl.gesture({ fingers = 4, direction = "horizontal", action = "workspace" })
hl.gesture({ fingers = 3, direction = "up",   action = yuos_minimize_active_workspace })
hl.gesture({ fingers = 3, direction = "down", action = yuos_restore_active_workspace })
hl.gesture({ fingers = 4, direction = "up",   action = yuos_minimize_active_workspace })
hl.gesture({ fingers = 4, direction = "down", action = yuos_restore_active_workspace })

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
_G.__yuos_etc_hyprland_loading = false
