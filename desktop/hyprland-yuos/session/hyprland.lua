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
            size = 8,
            passes = 3,
            vibrancy = 0.22,
        },
    },
    cursor = {
        no_warps = true,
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
hl.bind("SUPER + mouse:272", hl.dsp.window.drag(),   { mouse = true })
hl.bind("SUPER + mouse:273", hl.dsp.window.resize(), { mouse = true })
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
