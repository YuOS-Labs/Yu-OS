// SPDX-License-Identifier: GPL-3.0-only

#include "Hyprland.hpp"
#include "../hyprland/src/desktop/state/FocusState.hpp"
#include "../hyprland/src/desktop/view/window/Window.hpp"
#include "../hyprland/src/desktop/view/window/WindowMetadata.hpp"
#include "../hyprland/src/devices/IKeyboard.hpp"
#include "../hyprland/src/devices/IPointer.hpp"
#include "../hyprland/src/event/EventBus.hpp"
#include "../hyprland/src/helpers/time/Time.hpp"
#include "../hyprland/src/ipc/s2/S2.hpp"
#include "../hyprland/src/managers/SeatManager.hpp"
#include "../hyprland/src/managers/SessionLockManager.hpp"
#include "../hyprland/src/managers/input/InputManager.hpp"
#include "../hyprland/src/output/Monitor.hpp"
#include "../hyprland/src/protocols/core/Compositor.hpp"
#include "../hyprland/src/render/OpenGL.hpp"
#include "../hyprland/src/render/Renderer.hpp"
#include "../hyprland/src/render/gl/GLFramebuffer.hpp"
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
        constexpr double   TAKEOVER_DIST_PX     = 14.0;
        constexpr uint32_t LINUX_KEY_ESC        = 1;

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
        };

        std::optional<Frame>    current;
        uint64_t                visualActiveUntilMs = 0;
        uint64_t                takeoverUntilMs     = 0;
        std::string             takeoverReason;
        std::optional<Vector2D> mouseAnchor;
        uint64_t                mouseLastMs = 0;
        double                  mouseTravel = 0.0;
        uint64_t                lastEscMs   = 0;

        uint64_t                nowMs();

        void                    emitCursorEvent(const std::string& payload) {
            if (auto& s2 = IPC::Socket2::sock())
                s2->postEvent({.event = "yuos-agent-cursor", .data = payload});
        }

        void triggerTakeover(const char* kind) {
            const auto now = nowMs();
            current.reset();
            visualActiveUntilMs = 0;
            mouseAnchor.reset();
            mouseTravel     = 0.0;
            takeoverUntilMs = now + TAKEOVER_COOLDOWN_MS;
            takeoverReason  = std::string("User took control of the desktop (") + kind +
                "); stop visual automation and ask the user how to proceed";
            emitCursorEvent(std::string("takeover,") + kind);
        }

        void markVisualActive() {
            visualActiveUntilMs = nowMs() + ACTIVE_WINDOW_MS;
            mouseAnchor.reset();
            mouseTravel = 0.0;
        }

        void watchFocus() {
            const auto                               changed = [] { current.reset(); };
            auto&                                    events  = Event::bus()->m_events;
            [[maybe_unused]] static const std::array windowListeners{
                events.window.active.listen(changed),
                events.workspace.active.listen(changed),
                events.monitor.layoutChanged.listen(changed),
            };
            [[maybe_unused]] static const auto mouseMoveListener = events.input.mouse.move.listen([](Vector2D pos, Event::SCallbackInfo&) {
                const auto now = nowMs();
                if (now >= visualActiveUntilMs)
                    return;
                if (!mouseAnchor || now - mouseLastMs > 400) {
                    mouseAnchor = pos;
                    mouseTravel = 0.0;
                    mouseLastMs = now;
                    return;
                }
                mouseTravel += pos.distance(*mouseAnchor);
                mouseAnchor = pos;
                mouseLastMs = now;
                if (mouseTravel >= TAKEOVER_DIST_PX)
                    triggerTakeover("mouse");
            });
            [[maybe_unused]] static const auto mouseButtonListener = events.input.mouse.button.listen([](IPointer::SButtonEvent ev, Event::SCallbackInfo&) {
                if (ev.state == WL_POINTER_BUTTON_STATE_PRESSED && nowMs() < visualActiveUntilMs)
                    triggerTakeover("mouse");
            });
            [[maybe_unused]] static const auto keyListener = events.input.keyboard.key.listen([](IKeyboard::SKeyEvent ev, Event::SCallbackInfo&) {
                if (ev.state != WL_KEYBOARD_KEY_STATE_PRESSED || ev.keycode != LINUX_KEY_ESC)
                    return;
                const auto now = nowMs();
                if (now >= visualActiveUntilMs)
                    return;
                if (lastEscMs != 0 && now - lastEscMs <= DOUBLE_ESC_MS) {
                    lastEscMs = 0;
                    triggerTakeover("esc");
                } else {
                    lastEscMs = now;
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
                !window->m_ruleApplicator->noScreenShare().valueOrDefault() && !g_pSessionLockManager->isSessionLocked() && Desktop::focusState()->window() == window &&
                g_pHyprRenderer->shouldRenderWindow(window);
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
    }

    bool visualReady(const PHLWINDOW& window) {
        return g_pHyprRenderer && g_pHyprRenderer->type() == Render::IHyprRenderer::RT_GL && available(window);
    }

    std::string desktopVisual(const YuOsDesktopRequest& request, const PHLWINDOW& window) {
        watchFocus();
        if (nowMs() < takeoverUntilMs)
            return reply({.error = takeoverReason});
        if (!visualReady(window))
            return reply({.error = "The selected window is not active or permits no visual access"});
        if (request.kind == YUOS_DESKTOP_VISUAL_KEY) {
            const std::string keys(reinterpret_cast<const char*>(request.keys), strnlen(reinterpret_cast<const char*>(request.keys), sizeof(request.keys)));
            if (nowMs() >= request.expires_ms)
                return reply({.error = "Key request expired before dispatch; no key was sent"});
            markVisualActive();
            emitCursorEvent(std::format("key,{}", keys));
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
            if (!current || current->observation != observation)
                return reply({.error = "The observation was replaced or already used; observe the window again"});
            auto       snapshot = std::exchange(current, std::nullopt);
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
                !g_pInputManager->clickVisualWindow(window, point))
                return reply({.error = "The point is not an unobstructed input target in the observed window; no click was sent"});
            markVisualActive();
            emitCursorEvent(std::format("click,{},{:.1f},{:.1f}", monitor->m_name, point.x - monitor->m_position.x, point.y - monitor->m_position.y));
            return reply({.ok = true, .clicked = true});
        }

        current.reset();
        const auto   width  = static_cast<uint32_t>(nativePixels.x);
        const auto   height = static_cast<uint32_t>(nativePixels.y);
        const Region region = request.width ? Region{request.x, request.y, request.width, request.height} : Region{0, 0, width, height};
        if (!region.width || !region.height || region.width > width || region.height > height || region.x > width - region.width || region.y > height - region.height)
            return reply({.error = "The requested crop lies outside the window"});

        markVisualActive();
        if (request.width > 0 && region.width <= 32 && region.height <= 32) {
            const Vector2D previewPoint{
                geometry.x + (region.x + region.width * 0.5) / monitor->m_scale,
                geometry.y + (region.y + region.height * 0.5) / monitor->m_scale,
            };
            emitCursorEvent(std::format("move,{},{:.1f},{:.1f}", monitor->m_name, previewPoint.x - monitor->m_position.x, previewPoint.y - monitor->m_position.y));
        } else {
            emitCursorEvent("active");
        }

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
            current = Frame{window, monitor->m_id, monitor->m_transform, monitor->m_scale, geometry, nativePixels, region, observation, nowMs() + FRAME_TTL, std::move(pixels)};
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
