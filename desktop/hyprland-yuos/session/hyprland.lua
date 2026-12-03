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
    },
})

hl.curve("yuos-ease",  { type = "bezier", points = { {0.22, 1}, {0.36, 1} } })
hl.curve("yuos-space", { type = "bezier", points = { {0.19, 1}, {0.22, 1} } })

hl.animation({ leaf = "windowsIn",   enabled = true, speed = 1.6, bezier = "yuos-ease", style = "popin 96%" })
hl.animation({ leaf = "windowsOut",  enabled = true, speed = 1.6, bezier = "yuos-ease", style = "popin 96%" })
hl.animation({ leaf = "fadeIn",      enabled = true, speed = 1.6, bezier = "yuos-ease" })
hl.animation({ leaf = "fadeOut",     enabled = true, speed = 1.6, bezier = "yuos-ease" })
hl.animation({ leaf = "windowsMove", enabled = true, speed = 1.4, bezier = "yuos-ease" })

hl.animation({ leaf = "workspacesIn",  enabled = true, speed = 4.6, bezier = "yuos-space", style = "slide" })
hl.animation({ leaf = "workspacesOut", enabled = true, speed = 4.6, bezier = "yuos-space", style = "slide" })

-- QuietMenu.qml already fades and slides the menu on open and close.
hl.layer_rule({
    name = "yuos-top-menu",
    match = { namespace = "^caelestia-yuos-top-menu$" },
    no_anim = true,
})

hl.layer_rule({
    name = "yuos-mission-control",
    match = { namespace = "^(caelestia-)?yuos-mission-control$" },
    no_anim = true,
})

hl.layer_rule({
    name = "yuos-area-picker",
    match = { namespace = "^caelestia-yuos-area-picker$" },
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
local shell_ipc = "qs ipc -p /usr/lib/yuos/system-desktop/resources/usr/share/yuos-desktop-shell/shell.qml call -- "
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
hl.bind("XF86AudioRaiseVolume",  hl.dsp.exec_cmd("(wpctl set-volume -l 1.5 @DEFAULT_AUDIO_SINK@ 5%+ && wpctl set-mute @DEFAULT_AUDIO_SINK@ 0 || amixer -q sset Master 5%+ unmute); " .. osd_ipc .. "volume >/dev/null 2>&1 & " .. vol_sound), { locked = true, repeating = true })
hl.bind("XF86AudioLowerVolume",  hl.dsp.exec_cmd("(wpctl set-volume @DEFAULT_AUDIO_SINK@ 5%- || amixer -q sset Master 5%-); " .. osd_ipc .. "volume >/dev/null 2>&1 & " .. vol_sound), { locked = true, repeating = true })
hl.bind("XF86AudioMute",         hl.dsp.exec_cmd("(wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle || amixer -q sset Master toggle); " .. osd_ipc .. "volume >/dev/null 2>&1 &"), { locked = true })
hl.bind("XF86AudioMicMute",      hl.dsp.exec_cmd("(wpctl set-mute @DEFAULT_AUDIO_SOURCE@ toggle || amixer -q sset Capture toggle); " .. osd_ipc .. "mic >/dev/null 2>&1 &"), { locked = true })
hl.bind("XF86AudioPlay",         hl.dsp.exec_cmd("playerctl play-pause || true"), { locked = true })
hl.bind("XF86AudioPause",        hl.dsp.exec_cmd("playerctl pause || true"), { locked = true })
hl.bind("XF86AudioNext",         hl.dsp.exec_cmd("playerctl next || true"), { locked = true })
hl.bind("XF86AudioPrev",         hl.dsp.exec_cmd("playerctl previous || true"), { locked = true })
hl.bind("XF86AudioStop",         hl.dsp.exec_cmd("playerctl stop || true"), { locked = true })
hl.bind("XF86MonBrightnessUp",   hl.dsp.exec_cmd(yuos_backlight_cmd(5)), { locked = true, repeating = true })
hl.bind("XF86MonBrightnessDown", hl.dsp.exec_cmd(yuos_backlight_cmd(-5)), { locked = true, repeating = true })
hl.bind("XF86KbdBrightnessUp",   hl.dsp.exec_cmd("brightnessctl -d '*kbd_backlight*' set +25% || true"), { locked = true, repeating = true })
hl.bind("XF86KbdBrightnessDown", hl.dsp.exec_cmd("brightnessctl -d '*kbd_backlight*' set 25%- || true"), { locked = true, repeating = true })
hl.bind("XF86KbdLightOnOff",     hl.dsp.exec_cmd("brightnessctl -d '*kbd_backlight*' set 25%+ || true"), { locked = true })
hl.bind("XF86RFKill",            hl.dsp.exec_cmd("if [ \"$(nmcli radio wifi)\" = \"enabled\" ]; then nmcli radio wifi off; else nmcli radio wifi on; fi"), { locked = true })
hl.bind("XF86WLAN",              hl.dsp.exec_cmd("if [ \"$(nmcli radio wifi)\" = \"enabled\" ]; then nmcli radio wifi off; else nmcli radio wifi on; fi"), { locked = true })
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

-- macOS-style multi-finger touchpad gestures & dynamic Spaces:
-- Default to a single desktop space; users add/remove spaces from Mission Control's top bar.
-- 3-finger / 4-finger horizontal swipe switches between existing spaces;
-- 3-finger / 4-finger vertical swipe scrubs Mission Control (follow-fingers fan-out / fly-back).
_G.__yuos_gestures_v9 = true

local mc_dir = (os.getenv("HOME") or "") .. "/.cache/yuos"
local mc_open_file = mc_dir .. "/mc-open"
local mc_gesture_file = mc_dir .. "/mc-gesture"
local mc_spaces_file = mc_dir .. "/spaces"
local mc_active_space_file = mc_dir .. "/active-space"
pcall(os.execute, "mkdir -p '" .. mc_dir .. "'")
do
    local f = io.open(mc_open_file, "w")
    if f then
        f:write("0")
        f:close()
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

local function yuos_mc_is_open()
    local f = io.open(mc_open_file, "r")
    if not f then
        return false
    end
    local s = f:read("*a")
    f:close()
    return s and s:sub(1, 1) == "1"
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

local mc_drag = { active = false, base = 0.0, accum_y = 0.0, progress = 0.0, last_sent = -1.0, last_dy = 0.0, tick = 0 }
local MC_SWIPE_DIST = 140.0

local function yuos_mc_vertical_gesture()
    return {
        start = function(e)
            local opened = yuos_mc_is_open()
            if (not opened and e.direction == "DOWN") or (opened and e.direction == "UP") then
                mc_drag.active = false
                return
            end
            mc_drag.active = true
            mc_drag.base = opened and 1.0 or 0.0
            mc_drag.accum_y = 0.0
            mc_drag.last_dy = 0.0
            mc_drag.tick = 0
            mc_drag.progress = opened and 0.98 or 0.02
            mc_drag.last_sent = mc_drag.progress
            yuos_mc_emit(string.format("scrub:%.3f", mc_drag.progress), true)
        end,
        update = function(e)
            if not mc_drag.active then
                return
            end
            local dy = (e.delta and e.delta.y) or 0.0
            mc_drag.accum_y = mc_drag.accum_y + dy
            mc_drag.last_dy = dy
            local p = mc_drag.base - (mc_drag.accum_y / MC_SWIPE_DIST)
            if p < 0.0 then
                p = 0.0
            elseif p > 1.0 then
                p = 1.0
            end
            mc_drag.progress = p
            if math.abs(p - mc_drag.last_sent) >= 0.012 then
                mc_drag.last_sent = p
                mc_drag.tick = mc_drag.tick + 1
                yuos_mc_emit(string.format("scrub:%.3f", p), (mc_drag.tick % 2) == 0)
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
                target_open = (mc_drag.progress >= 0.22) or (mc_drag.last_dy <= -2.5)
            else
                target_open = not ((mc_drag.progress <= 0.78) or (mc_drag.last_dy >= 2.5))
            end
            yuos_mc_emit(target_open and "settle:1" or "settle:0", true)
        end,
    }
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

hl.gesture({ fingers = 3, direction = "horizontal", action = "workspace", scale = 1.0 })
hl.gesture({ fingers = 4, direction = "horizontal", action = "workspace", scale = 1.0 })
hl.gesture({ fingers = 3, direction = "vertical", action = yuos_mc_vertical_gesture() })
hl.gesture({ fingers = 4, direction = "vertical", action = yuos_mc_vertical_gesture() })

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
