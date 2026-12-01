#include "GlobalShortcuts.hpp"
#include "../helpers/time/Time.hpp"
#include "../hotkeys/Manager.hpp"

#include <algorithm>
#include <cctype>
#include <xkbcommon/xkbcommon.h>
#include <xkbcommon/xkbcommon-keysyms.h>

static std::string toUpperAscii(std::string_view sv) {
    std::string out(sv);
    std::ranges::transform(out, out.begin(), [](unsigned char c) { return static_cast<char>(std::toupper(c)); });
    return out;
}

static xkb_keysym_t parseKeyToken(const std::string& token) {
    if (token.empty())
        return XKB_KEY_NoSymbol;
    const auto UPPER = toUpperAscii(token);
    if (UPPER == "ESC")
        return XKB_KEY_Escape;
    if (UPPER == "ENTER" || UPPER == "RETURN")
        return XKB_KEY_Return;
    if (UPPER == "PGUP" || UPPER == "PAGEUP")
        return XKB_KEY_Page_Up;
    if (UPPER == "PGDN" || UPPER == "PAGEDOWN")
        return XKB_KEY_Page_Down;
    if (UPPER == "DEL")
        return XKB_KEY_Delete;
    if (UPPER == "INS")
        return XKB_KEY_Insert;
    if (UPPER == "BKSP" || UPPER == "BACKSPACE")
        return XKB_KEY_BackSpace;
    if (UPPER == "SPACE")
        return XKB_KEY_space;
    if (UPPER == "PRTSC" || UPPER == "SYSRQ")
        return XKB_KEY_Print;

    xkb_keysym_t sym = xkb_keysym_from_name(token.c_str(), XKB_KEYSYM_NO_FLAGS);
    if (sym == XKB_KEY_NoSymbol)
        sym = xkb_keysym_from_name(token.c_str(), XKB_KEYSYM_CASE_INSENSITIVE);
    return sym;
}

static std::optional<Hotkeys::STrigger> parseTriggerDescription(const char* raw) {
    if (!raw || !*raw)
        return std::nullopt;

    std::string_view sv(raw);
    std::vector<std::string> tokens;
    std::string current;
    for (char ch : sv) {
        if (ch == '+' || ch == ',' || ch == ' ' || ch == '\t' || ch == '-') {
            if (!current.empty()) {
                tokens.push_back(std::move(current));
                current.clear();
            }
        } else {
            current.push_back(ch);
        }
    }
    if (!current.empty())
        tokens.push_back(std::move(current));

    Input::ModifierMask mods   = Input::HL_MODIFIER_NONE;
    xkb_keysym_t        keySym = XKB_KEY_NoSymbol;

    for (const auto& tok : tokens) {
        const auto UPPER = toUpperAscii(tok);
        if (UPPER == "SUPER" || UPPER == "META" || UPPER == "WIN" || UPPER == "WINDOWS" || UPPER == "LOGO" || UPPER == "MOD4" || UPPER == "CMD" || UPPER == "COMMAND" ||
            UPPER == "MAINMOD" || UPPER == "$MAINMOD") {
            mods |= Input::HL_MODIFIER_META;
        } else if (UPPER == "CTRL" || UPPER == "CONTROL" || UPPER == "CONTROL_L" || UPPER == "CONTROL_R") {
            mods |= Input::HL_MODIFIER_CTRL;
        } else if (UPPER == "ALT" || UPPER == "MOD1" || UPPER == "OPT" || UPPER == "OPTION" || UPPER == "ALT_L" || UPPER == "ALT_R") {
            mods |= Input::HL_MODIFIER_ALT;
        } else if (UPPER == "SHIFT" || UPPER == "SHIFT_L" || UPPER == "SHIFT_R") {
            mods |= Input::HL_MODIFIER_SHIFT;
        } else if (UPPER == "CTRL_SHIFT" || UPPER == "SHIFT_CTRL") {
            mods |= Input::HL_MODIFIER_CTRL | Input::HL_MODIFIER_SHIFT;
        } else if (UPPER == "CTRL_ALT" || UPPER == "ALT_CTRL") {
            mods |= Input::HL_MODIFIER_CTRL | Input::HL_MODIFIER_ALT;
        } else if (UPPER == "SUPER_SHIFT" || UPPER == "SHIFT_SUPER") {
            mods |= Input::HL_MODIFIER_META | Input::HL_MODIFIER_SHIFT;
        } else {
            const auto SYM = parseKeyToken(tok);
            if (SYM != XKB_KEY_NoSymbol)
                keySym = SYM;
        }
    }

    if (keySym == XKB_KEY_NoSymbol)
        return std::nullopt;

    return Hotkeys::STrigger{
        .type = Hotkeys::eTriggerType::KEY,
        .code = keySym,
        .mods = mods,
    };
}

CShortcutClient::CShortcutClient(SP<CHyprlandGlobalShortcutsManagerV1> resource_) : m_resource(resource_) {
    if UNLIKELY (!good())
        return;

    m_resource->setOnDestroy([this](CHyprlandGlobalShortcutsManagerV1* pMgr) { PROTO::globalShortcuts->destroyResource(this); });
    m_resource->setDestroy([this](CHyprlandGlobalShortcutsManagerV1* pMgr) { PROTO::globalShortcuts->destroyResource(this); });

    m_resource->setRegisterShortcut([this](CHyprlandGlobalShortcutsManagerV1* pMgr, uint32_t shortcut, const char* id, const char* app_id, const char* description,
                                           const char* trigger_description) {
        const std::string idStr      = id ? id : "";
        const std::string appIdStr   = app_id ? app_id : "";
        const std::string descStr    = description ? description : "";
        const std::string triggerStr = trigger_description ? trigger_description : "";

        if UNLIKELY (PROTO::globalShortcuts->isTaken(appIdStr, idStr)) {
            m_resource->error(HYPRLAND_GLOBAL_SHORTCUTS_MANAGER_V1_ERROR_ALREADY_TAKEN, "Combination is taken");
            return;
        }

        const auto PSHORTCUT          = m_shortcuts.emplace_back(makeShared<SShortcut>(makeShared<CHyprlandGlobalShortcutV1>(m_resource->client(), m_resource->version(), shortcut)));
        PSHORTCUT->id                 = idStr;
        PSHORTCUT->description        = descStr;
        PSHORTCUT->appid              = appIdStr;
        PSHORTCUT->triggerDescription = triggerStr;
        PSHORTCUT->shortcut           = shortcut;

        if UNLIKELY (!PSHORTCUT->resource->resource()) {
            PSHORTCUT->resource->noMemory();
            m_shortcuts.pop_back();
            return;
        }

        if (const auto TRIGGER = parseTriggerDescription(trigger_description)) {
            auto dyn       = makeShared<SDynamicShortcutHotkey>();
            dyn->hotkey    = Hotkeys::mgr()->create();
            dyn->triggered = dyn->hotkey->m_events.triggered.listen([appIdStr, idStr](uint32_t, uint32_t) {
                if (PROTO::globalShortcuts)
                    PROTO::globalShortcuts->sendGlobalShortcutEvent(appIdStr, idStr, true);
            });
            dyn->released = dyn->hotkey->m_events.released.listen([appIdStr, idStr](uint32_t, uint32_t) {
                if (PROTO::globalShortcuts)
                    PROTO::globalShortcuts->sendGlobalShortcutEvent(appIdStr, idStr, false);
            });
            if (!dyn->hotkey->commit(*TRIGGER, appIdStr, descStr).denied)
                PSHORTCUT->dynamicHotkey = std::move(dyn);
        }

        PSHORTCUT->resource->setOnDestroy([this](CHyprlandGlobalShortcutV1* pMgr) { std::erase_if(m_shortcuts, [&](const auto& other) { return other->resource.get() == pMgr; }); });
        PSHORTCUT->resource->setDestroy([this](CHyprlandGlobalShortcutV1* pMgr) { std::erase_if(m_shortcuts, [&](const auto& other) { return other->resource.get() == pMgr; }); });
    });
}

bool CShortcutClient::good() {
    return m_resource->resource();
}

CGlobalShortcutsProtocol::CGlobalShortcutsProtocol(const wl_interface* iface, const int& ver, const std::string& name) : IWaylandProtocol(iface, ver, name) {
    ;
}

void CGlobalShortcutsProtocol::bindManager(wl_client* client, void* data, uint32_t ver, uint32_t id) {
    const auto RESOURCE = m_clients.emplace_back(makeShared<CShortcutClient>(makeShared<CHyprlandGlobalShortcutsManagerV1>(client, ver, id)));

    if UNLIKELY (!RESOURCE->good()) {
        wl_client_post_no_memory(client);
        m_clients.pop_back();
        return;
    }
}

void CGlobalShortcutsProtocol::destroyResource(CShortcutClient* client) {
    std::erase_if(m_clients, [&](const auto& other) { return other.get() == client; });
}

bool CGlobalShortcutsProtocol::isTaken(std::string appid, std::string trigger) {
    for (auto const& c : m_clients) {
        for (auto const& sh : c->m_shortcuts) {
            if (sh->appid == appid && sh->id == trigger) {
                return true;
            }
        }
    }

    return false;
}

void CGlobalShortcutsProtocol::sendGlobalShortcutEvent(std::string appid, std::string trigger, bool pressed) {
    for (auto const& c : m_clients) {
        for (auto const& sh : c->m_shortcuts) {
            if (sh->appid == appid && sh->id == trigger) {
                const auto [sec, nsec] = Time::secNsec(Time::steadyNow());
                uint32_t tvSecHi       = (sizeof(sec) > 4) ? sec >> 32 : 0;
                uint32_t tvSecLo       = sec & 0xFFFFFFFF;
                if (pressed)
                    sh->resource->sendPressed(tvSecHi, tvSecLo, nsec);
                else
                    sh->resource->sendReleased(tvSecHi, tvSecLo, nsec);
            }
        }
    }
}

std::vector<SShortcut> CGlobalShortcutsProtocol::getAllShortcuts() {
    std::vector<SShortcut> copy;
    // calculate the total number of shortcuts, precomputing size is linear
    // and potential reallocation is more costly then the added precompute overhead of looping
    // and finding the total size.
    size_t totalShortcuts = 0;
    for (const auto& c : m_clients) {
        totalShortcuts += c->m_shortcuts.size();
    }

    // reserve number of elements to avoid reallocations
    copy.reserve(totalShortcuts);

    for (const auto& c : m_clients) {
        for (const auto& sh : c->m_shortcuts) {
            copy.push_back(*sh);
        }
    }

    return copy;
}
