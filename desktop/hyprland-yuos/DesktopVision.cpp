// SPDX-License-Identifier: GPL-3.0-only

#include "Hyprland.hpp"
#include "../hyprland/src/desktop/state/FocusState.hpp"
#include "../hyprland/src/desktop/state/ViewState.hpp"
#include "../hyprland/src/desktop/view/window/Window.hpp"
#include "../hyprland/src/desktop/view/window/WindowMetadata.hpp"
#include "../hyprland/src/devices/IKeyboard.hpp"
#include "../hyprland/src/devices/IPointer.hpp"
#include "../hyprland/src/event/EventBus.hpp"
#include "../hyprland/src/helpers/time/Time.hpp"
#include "../hyprland/src/ipc/s2/S2.hpp"
#include "../hyprland/src/managers/SeatManager.hpp"
#include "../hyprland/src/managers/SessionLockManager.hpp"
#include "../hyprland/src/managers/eventLoop/EventLoopManager.hpp"
#include "../hyprland/src/managers/eventLoop/EventLoopTimer.hpp"
#include "../hyprland/src/managers/input/InputManager.hpp"
#include "../hyprland/src/managers/input/TextInput.hpp"
#include "../hyprland/src/output/Monitor.hpp"
#include "../hyprland/src/protocols/core/Compositor.hpp"
#include "../hyprland/src/protocols/core/Seat.hpp"
#include "../hyprland/src/render/OpenGL.hpp"
#include "../hyprland/src/render/Renderer.hpp"
#include "../hyprland/src/render/gl/GLFramebuffer.hpp"
#include "../hyprland/src/state/MonitorState.hpp"
#include <algorithm>
#include <array>
#include <cctype>
#include <cmath>
#include <cstring>
#include <ctime>
#include <format>
#include <glaze/json.hpp>
#include <memory>
#include <optional>
#include <utility>
#include <vector>

namespace YuOs {
    namespace {
        constexpr uint32_t MAX_PICTURE          = 640;
        constexpr uint32_t MAX_WINDOW           = 4096;
        constexpr uint64_t FRAME_TTL            = 90'000;
        constexpr uint64_t ACTIVE_WINDOW_MS     = 12'000;
        constexpr uint64_t TAKEOVER_COOLDOWN_MS = 3'000;
        constexpr uint64_t DOUBLE_ESC_MS        = 500;
        constexpr uint32_t LINUX_KEY_ESC        = 1;
        constexpr uint64_t MOUSE_STEP_MS        = 8;
        constexpr uint64_t MOUSE_PRESS_MS       = 60;
        constexpr uint64_t MOUSE_SETTLE_MS      = 150;
        constexpr uint64_t MOUSE_IDLE_MS        = 12'000;

        struct Region {
            uint32_t x, y, width, height;
        };

        struct Frame {
            PHLWINDOWREF         window;
            MONITORID            monitor;
            wl_output_transform  transform;
            double               scale;
            CBox                 geometry;
            Vector2D             nativePixels;
            Region               region;
            std::string          observation;
            uint64_t             expires;
            std::vector<uint8_t> rgba;
        };

        struct Reply {
            bool        ok = false;
            std::string error;
            std::string image;
            uint32_t    width         = 0;
            uint32_t    height        = 0;
            uint32_t    window_width  = 0;
            uint32_t    window_height = 0;
            uint32_t    origin_x      = 0;
            uint32_t    origin_y      = 0;
            bool        clickable     = false;
            bool        clicked       = false;
            bool        pressed       = false;
            uint32_t    glide_ms      = 0;
        };

        // The Agent works in several windows at once, so frames, activity and takeover are all per window.
        struct Activity {
            PHLWINDOWREF window;
            uint64_t     activeUntil = 0;
            uint64_t     takenUntil  = 0;
            std::string  reason;
            // Where the Agent last acted, relative to the window content.
            std::optional<Vector2D> spot;
        };

        // A mouse of the Agent. It really moves: every step sends the clients below it the events the
        // physical mouse would. The shell only draws it where it is.
        struct Mouse {
            uint32_t            id = 0;
            PHLWINDOWREF        window;
            Vector2D            position;
            Vector2D            from;
            Vector2D            to;
            uint64_t            startedMs  = 0;
            uint32_t            durationMs = 0;
            bool                flying     = false;
            bool                clicking   = false;
            uint64_t            releaseMs  = 0;
            uint64_t            busyUntil  = 0;
            uint64_t            idleAt     = 0;
            std::optional<CBox> box;
            bool                presses = false;
        };

        std::vector<Frame>    frames;
        std::vector<Activity> activities;
        std::vector<Mouse>    mice;
        SP<CEventLoopTimer>   mouseTimer;
        uint32_t              lastMouse = 0;
        uint64_t              lastEscMs = 0;

        uint64_t              nowMs();

        void                  emitCursorEvent(const std::string& data) {
            if (auto& s2 = IPC::Socket2::sock())
                s2->postEvent({.event = "yuos-agent-cursor", .data = data});
        }

        void removeMouse(const Mouse& mouse) {
            g_pSeatManager->removeAgentPointer(mouse.id);
            emitCursorEvent(std::format("gone,{}", mouse.id));
        }

        void placeMouse(Mouse& mouse, const Vector2D& point) {
            mouse.position      = point;
            const auto monitor  = State::monitorState()->query().vec(point).run();
            const auto hit      = g_pInputManager->visualHitAt(point);
            const auto physical = g_pSeatManager->m_state.pointerFocusResource.lock();
            // Only the target window may share its client with the user's own pointer.
            const bool taken = hit.surface && physical && physical->client() == hit.surface->client() && hit.window != mouse.window;
            g_pSeatManager->agentPointerMotion(mouse.id, taken ? nullptr : hit.surface, hit.local, Time::millis(Time::steadyNow()));
            if (monitor)
                emitCursorEvent(std::format("at,{},{},{:.1f},{:.1f}", mouse.id, monitor->m_name, point.x - monitor->m_position.x, point.y - monitor->m_position.y));
        }

        void arrive(const Mouse& mouse) {
            if (const auto monitor = State::monitorState()->query().vec(mouse.position).run(); monitor && mouse.box)
                emitCursorEvent(std::format("box,{},{},{:.1f},{:.1f},{:.1f},{:.1f}", mouse.id, monitor->m_name, mouse.box->x - monitor->m_position.x,
                                            mouse.box->y - monitor->m_position.y, mouse.box->w, mouse.box->h));
            if (mouse.presses)
                emitCursorEvent(std::format("press,{}", mouse.id));
        }

        void moveMice() {
            const auto now  = nowMs();
            auto       wake = MOUSE_IDLE_MS;
            for (auto& mouse : mice) {
                if (mouse.flying) {
                    const double t   = std::min(1.0, static_cast<double>(now - mouse.startedMs) / mouse.durationMs);
                    const double p   = t * t * t * (t * (t * 6 - 15) + 10);
                    const auto   way = mouse.to - mouse.from;
                    // A slight arc, like a hand moving a mouse.
                    const double arc = std::sin(M_PI * p) * 0.08;
                    placeMouse(mouse, t < 1 ? mouse.from + way * p + Vector2D{-way.y, way.x} * arc : mouse.to);
                    if (t >= 1) {
                        mouse.flying    = false;
                        mouse.busyUntil = now + MOUSE_SETTLE_MS;
                        arrive(mouse);
                    }
                }
                if (mouse.clicking && now >= mouse.releaseMs) {
                    mouse.clicking  = false;
                    mouse.busyUntil = now + MOUSE_SETTLE_MS;
                    g_pSeatManager->agentPointerButton(mouse.id, Time::millis(Time::steadyNow()), WL_POINTER_BUTTON_STATE_RELEASED);
                }
                if (mouse.flying || mouse.clicking || now < mouse.busyUntil)
                    wake = MOUSE_STEP_MS;
                else {
                    g_pSeatManager->setAgentPointerBusy(mouse.id, false);
                    wake = std::min(wake, mouse.idleAt > now ? mouse.idleAt - now : MOUSE_STEP_MS);
                }
            }
            std::erase_if(mice, [&](const auto& mouse) {
                const bool idle = now >= mouse.idleAt;
                if (idle)
                    removeMouse(mouse);
                return idle;
            });
            if (!mice.empty())
                mouseTimer->updateTimeout(std::chrono::milliseconds(wake));
        }

        void wakeMice() {
            if (!mouseTimer) {
                mouseTimer = makeShared<CEventLoopTimer>(std::nullopt, [](SP<CEventLoopTimer>, void*) { moveMice(); }, nullptr);
                g_pEventLoopManager->addTimer(mouseTimer);
            }
            mouseTimer->updateTimeout(std::chrono::milliseconds(MOUSE_STEP_MS));
        }

        // One step after another is one mouse travelling between windows. Only steps that
        // overlap in time need another one, which starts at the status pill on top of the screen.
        Mouse& mouseFor(const PHLWINDOW& window, const PHLMONITOR& monitor) {
            const auto now   = nowMs();
            auto       found = std::ranges::find_if(mice, [&](const auto& mouse) { return mouse.window == window; });
            if (found == mice.end())
                found = std::ranges::find_if(mice, [&](const auto& mouse) { return !mouse.flying && !mouse.clicking && now >= mouse.busyUntil; });
            auto& mouse = found != mice.end() ? *found :
                                                mice.emplace_back(Mouse{.id = ++lastMouse, .position = monitor->m_position + Vector2D{monitor->m_size.x / 2.0, 88.0}});
            mouse.window = window;
            mouse.idleAt = now + MOUSE_IDLE_MS;
            g_pSeatManager->setAgentPointerBusy(mouse.id, true);
            return mouse;
        }

        // Starts moving and returns how long the way takes, longer for a farther target.
        uint32_t flyTo(Mouse& mouse, const Vector2D& point, std::optional<CBox> box, bool presses) {
            const double distance = mouse.position.distance(point);
            mouse.from            = mouse.position;
            mouse.to              = point;
            mouse.box             = box;
            mouse.presses         = presses;
            mouse.startedMs       = nowMs();
            mouse.durationMs      = distance < 1 ? 1 : static_cast<uint32_t>(std::clamp(180.0 + distance * 0.45, 200.0, 650.0));
            mouse.flying          = true;
            wakeMice();
            return mouse.durationMs;
        }

        Activity& activityOf(const PHLWINDOW& window) {
            std::erase_if(activities, [](const auto& entry) { return entry.window.expired(); });
            const auto found = std::ranges::find_if(activities, [&](const auto& entry) { return entry.window == window; });
            return found != activities.end() ? *found : activities.emplace_back(Activity{.window = window});
        }

        void dropFrame(const PHLWINDOW& window) {
            std::erase_if(frames, [&](const auto& frame) { return frame.window.expired() || frame.window == window; });
        }

        void triggerTakeover(Activity& activity, const char* kind) {
            const auto window    = activity.window.lock();
            activity.activeUntil = 0;
            activity.takenUntil  = nowMs() + TAKEOVER_COOLDOWN_MS;
            activity.reason      = std::string("User took control of the desktop (") + kind + "); stop visual automation and ask the user how to proceed";
            if (!window)
                return;
            dropFrame(window);
            std::erase_if(mice, [&](const auto& mouse) {
                const bool here = mouse.window == window;
                if (here)
                    removeMouse(mouse);
                return here;
            });
            emitCursorEvent("takeover");
        }

        void markVisualActive(const PHLWINDOW& window) {
            activityOf(window).activeUntil = nowMs() + ACTIVE_WINDOW_MS;
        }

        // The window the physical pointer would click; null over the bar, dock or another layer.
        PHLWINDOW windowUnderPointer() {
            const auto window = Desktop::viewState()->hitTest().windowAt(g_pInputManager->getMouseCoordsInternal(),
                                                                         Desktop::View::RESERVED_EXTENTS | Desktop::View::INPUT_EXTENTS | Desktop::View::ALLOW_FLOATING);
            const auto focus  = g_pSeatManager->m_state.pointerFocus.lock();
            if (!window || (focus && window->wlSurface() && window->wlSurface()->resource() && focus->client() != window->wlSurface()->resource()->client()))
                return nullptr;
            return window;
        }

        void watchInput() {
            auto&                              events = Event::bus()->m_events;
            [[maybe_unused]] static const auto layoutListener = events.monitor.layoutChanged.listen([] { frames.clear(); });
            [[maybe_unused]] static const auto closeListener  = events.window.close.listen([](PHLWINDOW window) { dropFrame(window); });
            [[maybe_unused]] static const auto buttonListener = events.input.mouse.button.listen([](IPointer::SButtonEvent ev, Event::SCallbackInfo&) {
                if (ev.state != WL_POINTER_BUTTON_STATE_PRESSED || activities.empty())
                    return;
                const auto window = windowUnderPointer();
                for (auto& entry : activities) {
                    if (window && entry.window == window && nowMs() < entry.activeUntil)
                        triggerTakeover(entry, "mouse");
                }
            });
            [[maybe_unused]] static const auto keyListener = events.input.keyboard.key.listen([](IKeyboard::SKeyEvent ev, Event::SCallbackInfo&) {
                if (ev.state != WL_KEYBOARD_KEY_STATE_PRESSED || ev.keycode != LINUX_KEY_ESC)
                    return;
                const auto now = nowMs();
                if (now - std::exchange(lastEscMs, now) > DOUBLE_ESC_MS)
                    return;
                for (auto& entry : activities) {
                    if (now < entry.activeUntil)
                        triggerTakeover(entry, "esc");
                }
            });
        }

        std::string reply(Reply value) {
            if (auto json = glz::write_json(value))
                return *json;
            return R"({"ok":false,"error":"Desktop visual response could not be encoded"})";
        }

        uint64_t nowMs() {
            timespec ts{};
            if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0)
                return UINT64_MAX;
            return static_cast<uint64_t>(ts.tv_sec) * 1000 + ts.tv_nsec / 1'000'000;
        }

        bool available(const PHLWINDOW& window) {
            if (!window)
                return false;
            const auto& app = window->metadata().appID();
            return app != "yuos-desktop-reviews" && app != "polkit-mate-authentication-agent-1" && window->mapped() && !window->isHidden() && window->m_ruleApplicator &&
                !window->m_ruleApplicator->noScreenShare().valueOrDefault() && !g_pSessionLockManager->isSessionLocked() && g_pHyprRenderer->shouldRenderWindow(window);
        }

        std::vector<uint8_t> readPixels(const PHLWINDOW& window, const PHLMONITOR& monitor, const Vector2D& nativePixels, Region region, const Vector2D& size) {
            using Render::GL::g_pHyprOpenGL;
            if (g_pHyprRenderer->type() != Render::IHyprRenderer::RT_GL || !g_pHyprOpenGL)
                return {};
            auto frame = dynamicPointerCast<Render::GL::CGLFramebuffer>(g_pHyprRenderer->renderVisualWindow(window, monitor, nativePixels));
            if (!frame)
                return {};
            g_pHyprOpenGL->makeEGLCurrent();
            Render::GL::CFramebufferBindingGuard bindings{g_pHyprOpenGL};
            g_pHyprOpenGL->bindFramebuffer(GL_READ_FRAMEBUFFER, frame->getFBID());
            SP<Render::GL::CGLFramebuffer> preview;
            if (region.width != size.x || region.height != size.y) {
                preview = dynamicPointerCast<Render::GL::CGLFramebuffer>(g_pHyprRenderer->createFB("Yu OS visual preview"));
                if (!preview || !preview->alloc(size.x, size.y, DRM_FORMAT_ABGR8888))
                    return {};
                g_pHyprOpenGL->bindFramebuffer(GL_DRAW_FRAMEBUFFER, preview->getFBID());
                g_pHyprOpenGL->disableScissor();
                glBlitFramebuffer(region.x, region.y, region.x + region.width, region.y + region.height, 0, 0, size.x, size.y, GL_COLOR_BUFFER_BIT, GL_LINEAR);
                g_pHyprOpenGL->bindFramebuffer(GL_READ_FRAMEBUFFER, preview->getFBID());
                region.x = region.y = 0;
            }
            std::vector<uint8_t> bytes(static_cast<size_t>(size.x * size.y) * 4);
            // RPT_EXPORT uses the same top-first readback as the toplevel screencopy protocol.
            glReadPixels(region.x, region.y, size.x, size.y, GL_RGBA, GL_UNSIGNED_BYTE, bytes.data());
            if (glGetError() != GL_NO_ERROR)
                return {};
            return bytes;
        }

        std::string base64(const std::string& data) {
            constexpr char alphabet[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            std::string    result;
            result.reserve((data.size() + 2) / 3 * 4);
            for (size_t i = 0; i < data.size(); i += 3) {
                const auto a = static_cast<uint8_t>(data[i]);
                const auto b = i + 1 < data.size() ? static_cast<uint8_t>(data[i + 1]) : 0;
                const auto c = i + 2 < data.size() ? static_cast<uint8_t>(data[i + 2]) : 0;
                result.push_back(alphabet[a >> 2]);
                result.push_back(alphabet[((a & 3) << 4) | (b >> 4)]);
                result.push_back(i + 1 < data.size() ? alphabet[((b & 15) << 2) | (c >> 6)] : '=');
                result.push_back(i + 2 < data.size() ? alphabet[c & 63] : '=');
            }
            return result;
        }

        std::string encode(const std::vector<uint8_t>& rgba, int width, int height) {
            std::vector<uint32_t> rgb(static_cast<size_t>(width) * height);
            for (size_t i = 0; i < rgb.size(); ++i)
                rgb[i] = (static_cast<uint32_t>(rgba[4 * i]) << 16) | (static_cast<uint32_t>(rgba[4 * i + 1]) << 8) | rgba[4 * i + 2];

            std::unique_ptr<cairo_surface_t, decltype(&cairo_surface_destroy)> surface{
                cairo_image_surface_create_for_data(reinterpret_cast<uint8_t*>(rgb.data()), CAIRO_FORMAT_RGB24, width, height, width * 4),
                cairo_surface_destroy,
            };
            std::string png;
            const auto  append = [](void* buffer, const unsigned char* data, unsigned int len) {
                auto& bytes = *static_cast<std::string*>(buffer);
                if (len > 1'500'000 - bytes.size())
                    return CAIRO_STATUS_WRITE_ERROR;
                bytes.append(reinterpret_cast<const char*>(data), len);
                return CAIRO_STATUS_SUCCESS;
            };
            if (cairo_surface_write_to_png_stream(surface.get(), append, &png) != CAIRO_STATUS_SUCCESS)
                return {};
            return base64(png);
        }

        // Sends one key chord to the focused client only; physical keys and grabs win.
        std::optional<std::string> pressKeys(const PHLWINDOW& window, const std::string& chord) {
            if (g_pSessionLockManager->isSessionLocked())
                return "Session is locked; no key was sent";
            if (Desktop::focusState()->window() != window)
                return "The window does not hold keyboard focus; no key was sent";
            if (g_pInputManager->m_forcedFocus || !g_pInputManager->getKeysFromAllKBs().empty() || g_pSeatManager->m_seatGrab)
                return "Input is busy or grabbed; no key was sent";
            auto       focus         = g_pSeatManager->m_state.keyboardFocus.lock();
            const auto targetSurface = window->wlSurface() ? window->wlSurface()->resource() : decltype(window->wlSurface()->resource()){};
            if (targetSurface && (!focus || !g_pSeatManager->m_state.keyboardFocusResource || focus->client() != targetSurface->client())) {
                g_pSeatManager->setKeyboardFocus(targetSurface);
                focus = g_pSeatManager->m_state.keyboardFocus.lock();
            }
            if (!targetSurface || !focus || !g_pSeatManager->m_state.keyboardFocusResource ||
                focus->client() != targetSurface->client())
                return "The window does not hold keyboard focus; no key was sent";
            SP<IKeyboard> keyboard;
            for (const auto& candidate : g_pInputManager->m_keyboards) {
                if (candidate->m_active && !candidate->isVirtual() && candidate->m_xkbKeymap && candidate->m_xkbState) {
                    keyboard = candidate;
                    break;
                }
            }
            if (!keyboard) {
                for (const auto& candidate : g_pInputManager->m_keyboards) {
                    if (!candidate->isVirtual() && candidate->m_xkbKeymap && candidate->m_xkbState) {
                        keyboard = candidate;
                        break;
                    }
                }
            }
            if (!keyboard) {
                for (const auto& candidate : g_pInputManager->m_keyboards) {
                    if (candidate->m_xkbKeymap && candidate->m_xkbState) {
                        keyboard = candidate;
                        break;
                    }
                }
            }
            if (!keyboard)
                return "No keyboard keymap is available; no key was sent";
            const auto               keymap = keyboard->m_xkbKeymap;
            std::vector<std::string> tokens;
            for (size_t start = 0;;) {
                const auto end = chord.find('+', start);
                tokens.push_back(chord.substr(start, end - start));
                if (end == std::string::npos)
                    break;
                start = end + 1;
            }
            xkb_mod_mask_t mods = 0;
            const auto     modifier = [&](const char* name) {
                const auto index = xkb_keymap_mod_get_index(keymap, name);
                if (index == XKB_MOD_INVALID)
                    return false;
                mods |= 1U << index;
                return true;
            };
            for (size_t i = 0; i + 1 < tokens.size(); ++i) {
                auto token = tokens[i];
                std::ranges::transform(token, token.begin(), [](unsigned char c) { return std::tolower(c); });
                const char* name = token == "ctrl" || token == "control" ? XKB_MOD_NAME_CTRL :
                    token == "shift"                                     ? XKB_MOD_NAME_SHIFT :
                    token == "alt"                                       ? XKB_MOD_NAME_ALT :
                    token == "super" || token == "meta" || token == "logo" ? XKB_MOD_NAME_LOGO :
                                                                           nullptr;
                if (!name || !modifier(name))
                    return "Unknown modifier in key chord; no key was sent";
            }
            auto sym = xkb_keysym_from_name(tokens.back().c_str(), XKB_KEYSYM_NO_FLAGS);
            if (sym == XKB_KEY_NoSymbol)
                sym = xkb_keysym_from_name(tokens.back().c_str(), XKB_KEYSYM_CASE_INSENSITIVE);
            if (sym == XKB_KEY_NoSymbol)
                return "Unknown key name in chord; no key was sent";
            const auto    layout  = xkb_state_serialize_layout(keyboard->m_xkbState, XKB_STATE_LAYOUT_EFFECTIVE);
            xkb_keycode_t keycode = 0;
            bool          shifted = false;
            for (auto code = xkb_keymap_min_keycode(keymap); code <= xkb_keymap_max_keycode(keymap) && !keycode; ++code) {
                for (xkb_level_index_t level = 0; level < std::min<xkb_level_index_t>(2, xkb_keymap_num_levels_for_key(keymap, code, layout)) && !keycode; ++level) {
                    const xkb_keysym_t* syms  = nullptr;
                    const auto          count = xkb_keymap_key_get_syms_by_level(keymap, code, layout, level, &syms);
                    if (std::find(syms, syms + std::max(count, 0), sym) != syms + std::max(count, 0)) {
                        keycode = code;
                        shifted = level == 1;
                    }
                }
            }
            if (!keycode || (shifted && !modifier(XKB_MOD_NAME_SHIFT)))
                return "Key is not mapped in active keyboard layout; no key was sent";
            const auto previous = keyboard->m_modifiersState;
            const auto time     = Time::millis(Time::steadyNow());
            g_pSeatManager->sendKeyboardMods(mods, 0, previous.locked, previous.group);
            g_pSeatManager->sendKeyboardKey(time, keycode - 8, WL_KEYBOARD_KEY_STATE_PRESSED);
            g_pSeatManager->sendKeyboardKey(time, keycode - 8, WL_KEYBOARD_KEY_STATE_RELEASED);
            g_pSeatManager->sendKeyboardMods(previous.depressed, previous.latched, previous.locked, previous.group);
            return std::nullopt;
        }

        // The caret of the focused text input, else where the Agent last acted, else the middle of the window.
        Vector2D caretPoint(const PHLWINDOW& window, const CBox& geometry) {
            const auto input   = g_pInputManager->m_relay.getFocusedTextInput();
            const auto surface = input && input->hasCursorRectangle() ? input->focusedSurface() : nullptr;
            if (surface && window->wlSurface()->resource() && surface->client() == window->wlSurface()->resource()->client()) {
                const auto owner = Desktop::View::CWLSurface::fromResource(surface);
                if (const auto parent = owner ? owner->getSurfaceBoxGlobal() : std::nullopt) {
                    const auto caret = input->cursorBox();
                    return parent->pos() + caret.pos() + Vector2D{caret.w, caret.h * 0.6};
                }
            }
            return geometry.pos() + activityOf(window).spot.value_or(geometry.size() / 2.0);
        }

        // Moves the mouse to where the Agent is about to act and returns how long that takes.
        uint32_t pointAt(const YuOsDesktopRequest& request, const PHLWINDOW& window) {
            markVisualActive(window);
            const auto monitor = window->m_monitor.lock();
            if (!monitor || (!request.width && request.x == YUOS_POINTER_CLAIM))
                return 0;
            const auto geometry = window->getWindowMainSurfaceBox();
            const auto frame    = window->getWindowBoxUnified(Desktop::View::RESERVED_EXTENTS);
            const auto fly      = [&](const Vector2D& point, std::optional<CBox> box = std::nullopt, bool presses = true) {
                activityOf(window).spot = point - geometry.pos();
                return flyTo(mouseFor(window, monitor), point, box, presses);
            };
            if (request.width) {
                const auto box =
                    CBox{geometry.x + request.x, geometry.y + request.y, static_cast<double>(request.width), static_cast<double>(request.height)}.intersection(geometry);
                if (box.empty())
                    return fly(caretPoint(window, geometry));
                // A single pixel is where the Agent clicks next. A control is outlined, and the
                // mouse rests on its lower right so the text stays readable.
                if (request.width == 1 && request.height == 1)
                    return fly(box.pos(), std::nullopt, false);
                return fly(box.pos() + Vector2D{box.w * 0.74, box.h * (box.w > 200 ? 0.6 : 0.7)}, box);
            }
            // The compositor title bar and the App-drawn ones share this height and caption button width.
            if (request.x == YUOS_POINTER_TITLE)
                return fly({frame.x + frame.w / 2.0, frame.y + 16.0});
            if (request.x == YUOS_POINTER_CLOSE)
                return fly({frame.x + frame.w - 23.0, frame.y + 16.0});
            return fly(caretPoint(window, geometry));
        }

        // Presses at the mouse, which already is there, and lets go a moment later like a finger.
        bool clickAt(const PHLWINDOW& window, const PHLMONITOR& monitor, const Vector2D& point) {
            if (!g_pInputManager->visualClickTarget(window, point))
                return false;
            auto& mouse  = mouseFor(window, monitor);
            mouse.flying = false;
            placeMouse(mouse, point);
            if (!g_pSeatManager->agentPointerButton(mouse.id, Time::millis(Time::steadyNow()), WL_POINTER_BUTTON_STATE_PRESSED))
                return false;
            mouse.clicking  = true;
            mouse.releaseMs = nowMs() + MOUSE_PRESS_MS;
            emitCursorEvent(std::format("press,{}", mouse.id));
            wakeMice();
            return true;
        }
    }

    bool visualReady(const PHLWINDOW& window) {
        return g_pHyprRenderer && g_pHyprRenderer->type() == Render::IHyprRenderer::RT_GL && available(window);
    }

    std::string desktopVisual(const YuOsDesktopRequest& request, const PHLWINDOW& window) {
        watchInput();
        if (window) {
            if (const auto& activity = activityOf(window); nowMs() < activity.takenUntil)
                return reply({.error = activity.reason});
        }
        const bool ready = visualReady(window);
        if (request.kind == YUOS_DESKTOP_VISUAL_POINT) {
            return reply({.ok = true, .glide_ms = ready ? pointAt(request, window) : 0});
        }
        if (!ready)
            return reply({.error = "The selected window is not visible or permits no visual access"});
        if (request.kind == YUOS_DESKTOP_VISUAL_KEY) {
            const std::string keys(reinterpret_cast<const char*>(request.keys), strnlen(reinterpret_cast<const char*>(request.keys), sizeof(request.keys)));
            if (nowMs() >= request.expires_ms)
                return reply({.error = "Key request expired before dispatch; no key was sent"});
            markVisualActive(window);
            emitCursorEvent("key," + keys);
            if (const auto err = pressKeys(window, keys))
                return reply({.error = *err});
            return reply({.ok = true, .pressed = true});
        }
        const auto monitor  = window->m_monitor.lock();
        const auto geometry = window->getWindowMainSurfaceBox();
        if (!monitor || !monitor->m_output || monitor->isMirror() || monitor->m_cursorZoom->value() != 1.F ||
            geometry != window->geometricBox(Desktop::View::IGeometric::GEOMETRIC_GOAL) || !std::isfinite(monitor->m_scale) || monitor->m_scale <= 0 ||
            !std::isfinite(geometry.x) || !std::isfinite(geometry.y) || !std::isfinite(geometry.w) || !std::isfinite(geometry.h))
            return reply({.error = "The selected window has no usable display"});

        const auto nativePixels = (geometry.size() * monitor->m_scale).round();
        if (nativePixels.x < 1 || nativePixels.y < 1 || nativePixels.x > MAX_WINDOW || nativePixels.y > MAX_WINDOW)
            return reply({.error = "The selected window exceeds the visual frame bounds"});
        const auto observation = std::string(reinterpret_cast<const char*>(request.observation));

        if (request.kind == YUOS_DESKTOP_VISUAL_CLICK) {
            const auto found = std::ranges::find_if(frames, [&](const auto& frame) { return frame.window == window && frame.observation == observation; });
            if (found == frames.end())
                return reply({.error = "The observation was replaced or already used; observe the window again"});
            const auto snapshot = std::make_optional(std::move(*found));
            frames.erase(found);
            const auto region   = snapshot->region;
            if (nowMs() >= snapshot->expires || snapshot->window != window || snapshot->geometry != geometry || snapshot->monitor != monitor->m_id ||
                snapshot->transform != monitor->m_transform || snapshot->scale != monitor->m_scale || snapshot->nativePixels != nativePixels || request.x >= region.width ||
                request.y >= region.height)
                return reply({.error = "The window, output or observation changed; observe again before clicking"});
            const Vector2D cropSize{static_cast<int>(region.width), static_cast<int>(region.height)};
            const auto     livePixels = readPixels(window, monitor, nativePixels, region, cropSize);
            if (livePixels.size() != snapshot->rgba.size())
                return reply({.error = "The selected pixels changed; observe again before clicking"});
            // Compare only a 32x32 neighborhood around the click target so unrelated animations
            // or a blinking text caret elsewhere in the window do not reject the click.
            const uint32_t x0 = request.x > 16 ? request.x - 16 : 0;
            const uint32_t y0 = request.y > 16 ? request.y - 16 : 0;
            const uint32_t x1 = std::min<uint32_t>(region.width, request.x + 16);
            const uint32_t y1 = std::min<uint32_t>(region.height, request.y + 16);
            for (uint32_t row = y0; row < y1; ++row) {
                const size_t offset = (static_cast<size_t>(row) * region.width + x0) * 4;
                const size_t len    = static_cast<size_t>(x1 - x0) * 4;
                if (std::memcmp(livePixels.data() + offset, snapshot->rgba.data() + offset, len) != 0)
                    return reply({.error = "The selected pixels changed; observe again before clicking"});
            }
            const Vector2D point{
                geometry.x + (region.x + request.x + .5) / monitor->m_scale,
                geometry.y + (region.y + request.y + .5) / monitor->m_scale,
            };
            if (nowMs() >= request.expires_ms || !available(window) || !geometry.containsPoint(point) || !monitor->logicalBox().containsPoint(point) ||
                !clickAt(window, monitor, point))
                return reply({.error = "The point is not an unobstructed input target in the observed window; no click was sent"});
            markVisualActive(window);
            activityOf(window).spot = point - geometry.pos();
            return reply({.ok = true, .clicked = true});
        }

        dropFrame(window);
        const auto   width  = static_cast<uint32_t>(nativePixels.x);
        const auto   height = static_cast<uint32_t>(nativePixels.y);
        const Region region = request.width ? Region{request.x, request.y, request.width, request.height} : Region{0, 0, width, height};
        if (!region.width || !region.height || region.width > width || region.height > height || region.x > width - region.width || region.y > height - region.height)
            return reply({.error = "The requested crop lies outside the window"});

        markVisualActive(window);
        emitCursorEvent("active");

        const auto     longest = std::max(region.width, region.height);
        const auto     factor  = std::min(1.0, static_cast<double>(MAX_PICTURE) / longest);
        const Vector2D size{std::max(1.0, std::round(region.width * factor)), std::max(1.0, std::round(region.height * factor))};
        auto           pixels = readPixels(window, monitor, nativePixels, region, size);
        if (pixels.empty())
            return reply({.error = "The compositor could not read this window"});
        auto image = encode(pixels, size.x, size.y);
        if (image.empty() || nowMs() >= request.expires_ms)
            return reply({.error = "The window image did not fit the capture budget"});
        const bool clickable = longest <= MAX_PICTURE;
        if (clickable)
            frames.emplace_back(Frame{window, monitor->m_id, monitor->m_transform, monitor->m_scale, geometry, nativePixels, region, observation, nowMs() + FRAME_TTL, std::move(pixels)});
        return reply({.ok            = true,
                      .image         = std::move(image),
                      .width         = static_cast<uint32_t>(size.x),
                      .height        = static_cast<uint32_t>(size.y),
                      .window_width  = width,
                      .window_height = height,
                      .origin_x      = region.x,
                      .origin_y      = region.y,
                      .clickable     = clickable});
    }
}
