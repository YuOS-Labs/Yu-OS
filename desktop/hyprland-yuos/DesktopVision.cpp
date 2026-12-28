// SPDX-License-Identifier: GPL-3.0-only

#include "Hyprland.hpp"
#include "../hyprland/src/Compositor.hpp"
#include "../hyprland/src/desktop/state/FocusState.hpp"
#include "../hyprland/src/desktop/state/ViewState.hpp"
#include "../hyprland/src/desktop/state/WindowState.hpp"
#include "../hyprland/src/desktop/view/LayerSurface.hpp"
#include "../hyprland/src/desktop/view/Popup.hpp"
#include "../hyprland/src/desktop/view/window/Window.hpp"
#include "../hyprland/src/desktop/view/window/WindowMetadata.hpp"
#include "../hyprland/src/desktop/view/window/WindowPresentation.hpp"
#include "../hyprland/src/devices/IKeyboard.hpp"
#include "../hyprland/src/devices/IPointer.hpp"
#include "../hyprland/src/event/EventBus.hpp"
#include "../hyprland/src/helpers/time/Time.hpp"
#include "../hyprland/src/ipc/s2/S2.hpp"
#include "../hyprland/src/layout/LayoutManager.hpp"
#include "../hyprland/src/layout/target/Target.hpp"
#include "../hyprland/src/managers/SeatManager.hpp"
#include "../hyprland/src/managers/SessionLockManager.hpp"
#include "../hyprland/src/managers/XWaylandManager.hpp"
#include "../hyprland/src/managers/eventLoop/EventLoopManager.hpp"
#include "../hyprland/src/managers/eventLoop/EventLoopTimer.hpp"
#include "../hyprland/src/managers/fullscreen/FullscreenController.hpp"
#include "../hyprland/src/managers/input/InputManager.hpp"
#include "../hyprland/src/managers/input/TextInput.hpp"
#include "../hyprland/src/output/Monitor.hpp"
#include "../hyprland/src/protocols/FocusGrab.hpp"
#include "../hyprland/src/protocols/InputCapture.hpp"
#include "../hyprland/src/protocols/XDGShell.hpp"
#include "../hyprland/src/protocols/core/Compositor.hpp"
#include "../hyprland/src/protocols/core/DataDevice.hpp"
#include "../hyprland/src/protocols/core/Seat.hpp"
#include "../hyprland/src/render/OpenGL.hpp"
#include "../hyprland/src/render/Renderer.hpp"
#include "../hyprland/src/render/gl/GLFramebuffer.hpp"
#include "../hyprland/src/state/MonitorState.hpp"
#include <algorithm>
#include <array>
#include <cctype>
#include <cmath>
#include <csetjmp>
#include <cstdio>
#include <cstring>
#include <ctime>
#include <deque>
#include <expected>
#include <format>
#include <functional>
#include <glaze/json.hpp>
#include <jpeglib.h>
#include <linux/input-event-codes.h>
#include <memory>
#include <optional>
#include <utility>
#include <vector>

namespace YuOs {
    // The Agent's own window, the Live Voice panel and the island. The Agent's pictures show what is
    // behind them, and its mouse goes through them to that. So it cannot answer its own approvals either.
    bool agentUi(const PHLWINDOW& window) {
        return window->metadata().appID().contains("com.yuos.Agent");
    }

    bool agentUi(const PHLLS& layer) {
        const auto& name = layer->m_namespace;
        return name.contains("yuos-agent") || name.contains("yuos-island");
    }

    // Left out of the Agent's pictures: its own interface, and what only the user may answer, which are
    // permission, password and screen sharing dialogs.
    bool hiddenFromAgent(const PHLWINDOW& window) {
        constexpr std::array NAMES = {"yuos-desktop-reviews", "polkit", "share-picker", "gcr-prompter", "askpass", "pinentry"};
        const auto&          app   = window->metadata().appID();
        return agentUi(window) || std::ranges::any_of(NAMES, [&](const auto* name) { return app.contains(name); });
    }

    bool hiddenFromAgent(const PHLLS& layer) {
        const auto& name = layer->m_namespace;
        return agentUi(layer) || name.contains("permission-review") || name.contains("polkit");
    }

    namespace {
        using SHit = CInputManager::SVisualHit;

        constexpr uint32_t MAX_PICTURE          = 1280;
        constexpr uint32_t MAX_WINDOW           = 8192;
        constexpr uint64_t FRAME_TTL            = 90'000;
        constexpr uint64_t ACTIVE_WINDOW_MS     = 12'000;
        constexpr uint64_t TAKEOVER_COOLDOWN_MS = 3'000;
        constexpr uint64_t DOUBLE_ESC_MS        = 500;
        constexpr uint64_t USER_TYPING_MS       = 1'500;
        constexpr uint64_t WINDOW_OPENS_MS      = 15'000;
        constexpr uint64_t MOUSE_STEP_MS        = 8;
        constexpr uint64_t MOUSE_PRESS_MS       = 60;
        constexpr uint64_t MOUSE_REPEAT_MS      = 140;
        constexpr uint64_t MOUSE_NOTCH_MS       = 45;
        constexpr uint64_t MOUSE_HOLD_MS        = 150;
        constexpr uint64_t MOUSE_SETTLE_MS      = 150;
        constexpr uint64_t MOUSE_IDLE_MS        = 12'000;
        constexpr double   WHEEL_NOTCH          = 15.0;
        constexpr uint64_t DRAW_STEP_MS         = 16;
        constexpr uint64_t MARK_CHECK_MS        = 300;
        constexpr size_t   MAX_MARKS            = 32;
        constexpr double   MARK_PICTURE         = 640.0;

        struct Region {
            uint32_t x, y, width, height;
        };

        // What the Agent looks at: one window, or a whole output when `window` is null.
        struct Scene {
            PHLWINDOW  window;
            PHLMONITOR monitor;
            CBox       geometry;
            Vector2D   pixels;
        };

        struct Frame {
            PHLWINDOWREF         window;
            MONITORID            monitor;
            wl_output_transform  transform;
            double               scale;
            CBox                 geometry;
            Vector2D             pixels;
            Region               region;
            Vector2D             size;
            std::string          observation;
            uint64_t             expires;
            std::vector<uint8_t> rgba;

            bool shows(const Scene& scene) const {
                return window == scene.window && monitor == scene.monitor->m_id && transform == scene.monitor->m_transform && scale == scene.monitor->m_scale &&
                    geometry == scene.geometry && pixels == scene.pixels;
            }

            Vector2D pointAt(uint32_t x, uint32_t y) const {
                return geometry.pos() + Vector2D{region.x + (x + .5) * region.width / size.x, region.y + (y + .5) * region.height / size.y} / scale;
            }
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
            uint32_t    duration_ms   = 0;
            // The user's own mouse in this picture, or -1 when it is elsewhere.
            int32_t     user_x = -1;
            int32_t     user_y = -1;
            // The windows had stopped drawing, so this may be an old picture.
            bool        stale = false;
        };

        // Logical coordinates on the output; no window means the desktop itself.
        struct MarkReply {
            bool                  ok = true;
            uint64_t              mark;
            bool                  shown = true; // not while another window covers it
            std::string           output;
            std::array<double, 4> area{};
            std::array<double, 4> window{};
        };

        // Something the Desktop Shell draws for the user. This keeps it on the content it is about:
        // it moves with its window, hides with it, and goes away when that content does.
        struct Mark {
            uint64_t          id = 0;
            PHLWINDOWREF      window;
            bool              attached = false; // to a window
            CBox              area;             // in the window, else on the desktop; empty when it is about nothing on screen
            std::vector<bool> outline;
            std::string       place; // the last event about it
        };

        // Activity and takeover are per window; `desktop` stands for everything that is not a window.
        struct Activity {
            PHLWINDOWREF            window;
            bool                    desktop     = false;
            uint64_t                activeUntil = 0;
            uint64_t                takenUntil  = 0;
            std::string             reason;
            std::optional<Vector2D> spot; // where the Agent last acted, relative to the window content
        };

        // A mouse of the Agent. It works like the user's: every step, press and wheel notch sends the
        // clients below it the events of a physical mouse. The shell only draws it where it is.
        struct Mouse {
            struct Action {
                uint64_t                    at = 0;
                std::function<void(Mouse&)> run;
            };

            uint32_t                   id = 0;
            PHLWINDOWREF               window;
            wl_client*                 client = nullptr; // at the target
            std::string                step;
            std::optional<Frame>       frame; // the picture the target was chosen in
            Vector2D                   position;
            Vector2D                   from;
            Vector2D                   to;
            uint64_t                   startedMs  = 0;
            uint32_t                   durationMs = 0;
            bool                       flying     = false;
            uint64_t                   busyUntil  = 0;
            uint64_t                   idleAt     = 0;
            std::deque<Action>         script;

            uint32_t                   held = 0;
            WP<CWLSurfaceResource>     grab; // a pressed button keeps its surface
            Vector2D                   grabLocal;
            Vector2D                   grabPoint;
            Vector2D                   grabScale;

            PHLWINDOWREF               carried; // a window dragged by its title bar or edge
            uint32_t                   edges = 0;
            CBox                       carriedBox;
        };

        std::vector<Frame>    frames;
        std::vector<Activity> activities;
        std::vector<Mouse>    mice;
        std::vector<Mark>     marks;
        SP<CEventLoopTimer>   mouseTimer;
        SP<CEventLoopTimer>   markTimer;
        SP<CEventLoopTimer>   drawTimer;
        uint64_t              drawUntil = 0;
        bool                  markCheck = false;
        uint64_t              lastMark  = 0;
        uint32_t              lastMouse = 0;
        uint64_t              lastEscMs = 0;
        uint64_t              lastKeyMs = 0;
        uint64_t              lastUserMs = 0;

        // Keys go where the Agent clicked last, or to the window which that click brought up.
        struct {
            PHLWINDOWREF window;
            PHLLSREF     layer;
            uint64_t     at = 0;
        } lastPress;

        uint64_t nowMs() {
            timespec ts{};
            if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0)
                return UINT64_MAX;
            return static_cast<uint64_t>(ts.tv_sec) * 1000 + ts.tv_nsec / 1'000'000;
        }

        uint32_t eventTime() {
            return Time::millis(Time::steadyNow());
        }

        void emitCursorEvent(const std::string& data) {
            if (auto& s2 = IPC::Socket2::sock())
                s2->postEvent({.event = "yuos-agent-cursor", .data = data});
        }

        void emitCanvasEvent(const std::string& data) {
            if (auto& s2 = IPC::Socket2::sock())
                s2->postEvent({.event = "yuos-agent-canvas", .data = data});
        }

        void clearMarks() {
            if (marks.empty())
                return;
            marks.clear();
            emitCanvasEvent("clear");
        }

        template <typename T>
        std::string reply(T value) {
            if (auto json = glz::write_json(value))
                return *json;
            return R"({"ok":false,"error":"Desktop visual response could not be encoded"})";
        }

        std::string refuse(std::string error) {
            return reply(Reply{.error = std::move(error)});
        }

        Activity& activityOf(const PHLWINDOW& window) {
            std::erase_if(activities, [](const auto& entry) { return !entry.desktop && entry.window.expired(); });
            const auto found = std::ranges::find_if(activities, [&](const auto& entry) { return window ? entry.window == window : entry.desktop; });
            return found != activities.end() ? *found : activities.emplace_back(Activity{.window = window, .desktop = !window});
        }

        void markActive(const PHLWINDOW& window) {
            activityOf(window).activeUntil = nowMs() + ACTIVE_WINDOW_MS;
        }

        void dropFrames(const PHLWINDOW& window) {
            std::erase_if(frames, [&](const auto& frame) { return frame.window == window; });
        }

        bool shielded(const PHLWINDOW& window) {
            return hiddenFromAgent(window) || !window->m_ruleApplicator || window->m_ruleApplicator->noScreenShare().valueOrDefault();
        }

        bool shielded(const PHLLS& layer) {
            return hiddenFromAgent(layer) || !layer->m_ruleApplicator || layer->m_ruleApplicator->noScreenShare().valueOrDefault();
        }

        // What the Agent's mouse is over at this point.
        SHit hitAt(const Vector2D& point) {
            return g_pInputManager->visualHitAt(point, true);
        }

        bool inside(const SHit& hit) {
            return CBox{{}, hit.surface->m_current.size}.containsPoint(hit.local);
        }

        // Why the Agent may not press or drop here.
        std::optional<std::string> refusal(const SHit& hit) {
            if (!hit.surface || !hit.surface->m_mapped || (!hit.window && !hit.layer))
                return "Nothing there takes mouse input";
            if ((hit.window && shielded(hit.window)) || (hit.layer && shielded(hit.layer)))
                return "Only the user may answer this dialog; ask the user";
            if (inside(hit) ? !hit.surface->m_current.inputIsInfinite && !hit.surface->m_current.input.containsPoint(hit.local) : !hit.window)
                return "Nothing there takes mouse input";
            return std::nullopt;
        }

        CBox carriedBox(const Mouse& mouse, const PHLWINDOW& window) {
            const auto way = mouse.position - mouse.grabPoint;
            CBox       box = mouse.carriedBox;
            if (!mouse.edges)
                return box.translate(way).round();
            const auto   smallest = window->layoutTarget()->minSize().value_or(Vector2D{120, 80});
            const auto   largest  = window->layoutTarget()->maxSize().value_or(Math::VECTOR2D_MAX);
            const double width    = std::clamp(box.w + (mouse.edges & 8 ? way.x : mouse.edges & 4 ? -way.x : 0.0), smallest.x, std::max(smallest.x, largest.x));
            const double height   = std::clamp(box.h + (mouse.edges & 2 ? way.y : mouse.edges & 1 ? -way.y : 0.0), smallest.y, std::max(smallest.y, largest.y));
            if (mouse.edges & 4)
                box.x += box.w - width;
            if (mouse.edges & 1)
                box.y += box.h - height;
            box.w = width;
            box.h = height;
            return box.round();
        }

        void carry(Mouse& mouse, const PHLWINDOW& window, uint32_t edges) {
            const auto target = window->layoutTarget();
            if (!target || !target->floating() || Fullscreen::controller()->isFullscreen(window) || window->m_ruleApplicator->noXdgDrags().valueOrDefault())
                return;
            mouse.carried    = window;
            mouse.edges      = edges;
            mouse.carriedBox = target->position();
            mouse.grabPoint  = mouse.position;
            g_pSeatManager->agentPointerMotion(mouse.id, nullptr, {}, eventTime());
        }

        // The window edge at a point outside of its content, as in xdg_toplevel.resize; none on the title bar.
        uint32_t edgesAt(const PHLWINDOW& window, const Vector2D& point) {
            const auto box   = window->geometricBox(Desktop::View::IGeometric::GEOMETRIC_CURRENT);
            const auto outer = window->getWindowBoxUnified(Desktop::View::RESERVED_EXTENTS);
            return (point.y < outer.y ? 1U : point.y >= box.y + box.h ? 2U : 0U) | (point.x < box.x ? 4U : point.x >= box.x + box.w ? 8U : 0U);
        }

        void placeMouse(Mouse& mouse, const Vector2D& point) {
            mouse.position = point;
            const auto time = eventTime();
            if (const auto window = mouse.carried.lock()) {
                const auto target = window->layoutTarget();
                target->damageEntire();
                target->setPositionGlobal(carriedBox(mouse, window));
                target->warpPositionSize();
            } else if (mouse.held && PROTO::data->agentDndActive()) {
                const auto hit = hitAt(point);
                g_pSeatManager->agentPointerMotion(mouse.id, nullptr, {}, time);
                PROTO::data->agentDndMotion(refusal(hit) ? nullptr : hit.surface, hit.local, point);
            } else if (mouse.held) {
                if (const auto surface = mouse.grab.lock())
                    g_pSeatManager->agentPointerMotion(mouse.id, surface, mouse.grabLocal + (point - mouse.grabPoint) * mouse.grabScale, time);
            } else {
                const auto hit      = hitAt(point);
                const auto client   = hit.surface && inside(hit) ? hit.surface->client() : nullptr;
                const auto physical = g_pSeatManager->m_state.pointerFocusResource.lock();
                // On its way the mouse leaves the client alone that the user's own pointer is in.
                const bool taken = client != mouse.client && physical && physical->client() == client;
                g_pSeatManager->agentPointerMotion(mouse.id, client && !taken ? hit.surface : nullptr, hit.local, time);
            }
            if (const auto monitor = State::monitorState()->query().vec(point).run())
                emitCursorEvent(std::format("at,{},{},{:.1f},{:.1f}", mouse.id, monitor->m_name, point.x - monitor->m_position.x, point.y - monitor->m_position.y));
        }

        void release(Mouse& mouse) {
            const auto button = std::exchange(mouse.held, 0);
            if (!button)
                return;
            if (const auto window = mouse.carried.lock()) {
                // Also hands the window over to the output it was dropped on.
                g_layoutManager->setTargetGeom(window->layoutTarget()->position(), window->layoutTarget());
                mouse.carried.reset();
            } else if (PROTO::data->agentDndActive())
                PROTO::data->agentDndEnd(true);
            else
                g_pSeatManager->agentPointerButton(mouse.id, eventTime(), button, WL_POINTER_BUTTON_STATE_RELEASED);
            mouse.grab.reset();
        }

        // The user's own keys, buttons and drags always come first.
        std::optional<std::string> inputBusy(const wl_client* client) {
            if (g_pInputManager->m_forcedFocus || Desktop::viewState()->query().forceFocus().runWindow() || PROTO::data->dndActive() || PROTO::inputCapture->isCaptured() ||
                g_layoutManager->dragController()->target() || g_pInputManager->isConstrained() || g_pInputManager->isLocked())
                return "The user's own input is busy; try again in a moment";
            const auto& seat = g_pSeatManager->m_state;
            if ((g_pInputManager->hasHeldButtons() && seat.pointerFocusResource && seat.pointerFocusResource->client() == client) ||
                (!g_pInputManager->getKeysFromAllKBs().empty() && seat.keyboardFocusResource && seat.keyboardFocusResource->client() == client))
                return "The user is using this application right now; try again in a moment";
            return std::nullopt;
        }

        // What the mouse is on now, when the Agent may act there and it still is what the Agent chose.
        std::expected<SHit, std::string> target(const Mouse& mouse) {
            const auto hit = hitAt(mouse.position);
            if (const auto no = refusal(hit))
                return std::unexpected(*no);
            if (mouse.window != hit.window || hit.surface->client() != mouse.client)
                return std::unexpected("Something else covers this place now; observe again");
            if (const auto busy = inputBusy(mouse.client))
                return std::unexpected(*busy);
            return hit;
        }

        std::optional<std::string> press(Mouse& mouse, uint32_t button, bool drags = false) {
            const auto hit = target(mouse);
            if (!hit)
                return hit.error();
            PROTO::xdgShell->dismissAgentPopups(mouse.client);
            PROTO::focusGrab->clearAgentGrabs(hit->surface);
            lastPress = {hit->window, hit->layer, nowMs()};
            emitCursorEvent(std::format("press,{}", mouse.id));
            // A click brings a window up. The keyboard stays with the user.
            if (hit->window)
                Desktop::windowState()->raise(hit->window);

            // The title bar the compositor draws belongs to no client.
            if (!inside(*hit)) {
                if (button != BTN_LEFT)
                    return "A title bar only takes the left button";
                if (drags) {
                    carry(mouse, hit->window, edgesAt(hit->window, mouse.position));
                    mouse.held = button;
                } else
                    hit->window->presentation().checkInputOnDecorations(
                        INPUT_TYPE_BUTTON, mouse.position,
                        IPointer::SButtonEvent{.timeMs = eventTime(), .button = button, .state = WL_POINTER_BUTTON_STATE_PRESSED, .agent = true});
                return std::nullopt;
            }

            g_pSeatManager->agentPointerMotion(mouse.id, hit->surface, hit->local, eventTime());
            if (!g_pSeatManager->agentPointerButton(mouse.id, eventTime(), button, WL_POINTER_BUTTON_STATE_PRESSED))
                return "This application takes no mouse input";
            mouse.held      = button;
            mouse.grab      = hit->surface;
            mouse.grabLocal = hit->local;
            mouse.grabPoint = mouse.position;
            mouse.grabScale = hit->window && hit->window->backend().isX11() ? hit->window->backend().surfaceLocalToBuffer({1, 1}) : Vector2D{1, 1};
            return std::nullopt;
        }

        void removeMouse(Mouse& mouse) {
            if (mouse.held && PROTO::data->agentDndActive())
                PROTO::data->agentDndEnd(false);
            g_pSeatManager->removeAgentPointer(mouse.id);
            emitCursorEvent(std::format("gone,{}", mouse.id));
        }

        void moveMice() {
            const auto now  = nowMs();
            auto       wake = MOUSE_IDLE_MS;
            for (auto& mouse : mice) {
                if (mouse.flying) {
                    const double t   = std::min(1.0, static_cast<double>(now - mouse.startedMs) / mouse.durationMs);
                    const double p   = t * t * t * (t * (t * 6 - 15) + 10);
                    const auto   way = mouse.to - mouse.from;
                    // A slight arc, like a hand moving a mouse; straight while it holds something.
                    const double arc = mouse.held ? 0.0 : std::sin(M_PI * p) * 0.08;
                    placeMouse(mouse, t < 1 ? mouse.from + way * p + Vector2D{-way.y, way.x} * arc : mouse.to);
                    if (t >= 1) {
                        mouse.flying    = false;
                        mouse.busyUntil = now + MOUSE_SETTLE_MS;
                    }
                }
                while (!mouse.script.empty() && now >= mouse.script.front().at) {
                    const auto action = std::move(mouse.script.front());
                    mouse.script.pop_front();
                    action.run(mouse);
                    mouse.busyUntil = now + MOUSE_SETTLE_MS;
                }
                if (mouse.flying || !mouse.script.empty() || now < mouse.busyUntil)
                    wake = MOUSE_STEP_MS;
                else {
                    g_pSeatManager->setAgentPointerBusy(mouse.id, false);
                    wake = std::min(wake, mouse.idleAt > now ? mouse.idleAt - now : MOUSE_STEP_MS);
                }
            }
            std::erase_if(mice, [&](auto& mouse) {
                const bool idle = now >= mouse.idleAt && mouse.script.empty() && !mouse.flying;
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

        // One step after another is one mouse travelling. Only steps that overlap in time
        // need another one, which starts at the status pill on top of the screen.
        Mouse& freeMouse(const PHLMONITOR& monitor) {
            const auto now   = nowMs();
            const auto found = std::ranges::find_if(mice, [&](const auto& mouse) { return !mouse.flying && mouse.script.empty() && now >= mouse.busyUntil; });
            auto&      mouse = found != mice.end() ? *found :
                                                     mice.emplace_back(Mouse{.id = ++lastMouse, .position = monitor->m_position + Vector2D{monitor->m_size.x / 2.0, 88.0}});
            mouse.idleAt = now + MOUSE_IDLE_MS;
            g_pSeatManager->setAgentPointerBusy(mouse.id, true);
            return mouse;
        }

        // Starts moving and returns how long the way takes, longer for a farther target.
        uint32_t fly(Mouse& mouse, const Vector2D& point) {
            const double distance = mouse.position.distance(point);
            mouse.from            = mouse.position;
            mouse.to              = point;
            mouse.startedMs       = nowMs();
            mouse.durationMs      = distance < 1 ? 1 : static_cast<uint32_t>(std::clamp(180.0 + distance * 0.45, 200.0, 650.0) * (mouse.held ? 1.6 : 1.0));
            mouse.flying          = true;
            mouse.idleAt          = mouse.startedMs + mouse.durationMs + MOUSE_IDLE_MS;
            wakeMice();
            return mouse.durationMs;
        }

        void triggerTakeover(Activity& activity, const char* kind) {
            const auto window    = activity.window.lock();
            activity.activeUntil = 0;
            activity.takenUntil  = nowMs() + TAKEOVER_COOLDOWN_MS;
            activity.reason      = std::string("User took control of the desktop (") + kind + "); stop visual automation and ask the user how to proceed";
            dropFrames(window);
            std::erase_if(mice, [&](auto& mouse) {
                const bool here = mouse.window == window;
                if (here)
                    removeMouse(mouse);
                return here;
            });
            emitCursorEvent("takeover");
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

        void windowCameUp(const PHLWINDOW& window) {
            if (window && lastPress.at > lastUserMs && nowMs() - lastPress.at < WINDOW_OPENS_MS)
                lastPress.window = window;
        }

        void watchInput() {
            auto&                              events = Event::bus()->m_events;
            [[maybe_unused]] static const auto openListener   = events.window.open.listen([](PHLWINDOW window) { windowCameUp(window); });
            [[maybe_unused]] static const auto activeListener = events.window.active.listen([](PHLWINDOW window, Desktop::eFocusReason) { windowCameUp(window); });
            [[maybe_unused]] static const auto layoutListener = events.monitor.layoutChanged.listen([] { frames.clear(); });
            [[maybe_unused]] static const auto closeListener  = events.window.close.listen([](PHLWINDOW window) { dropFrames(window); });
            // A client moves or resizes its own window: it follows the mouse that pressed it.
            [[maybe_unused]] static const auto dragListener = g_pSeatManager->m_events.agentWindowDrag.listen([](const CSeatManager::SAgentWindowDrag& drag) {
                const auto surface = drag.surface.lock();
                const auto mouse   = std::ranges::find_if(mice, [&](const auto& entry) { return surface && entry.held && entry.grab && entry.grab->client() == surface->client(); });
                if (mouse != mice.end() && !mouse->window.expired())
                    carry(*mouse, mouse->window.lock(), drag.edges);
            });
            // What someone does at the lock screen is not about the desktop behind it.
            [[maybe_unused]] static const auto buttonListener = events.input.mouse.button.listen([](IPointer::SButtonEvent ev, Event::SCallbackInfo&) {
                if (ev.state != WL_POINTER_BUTTON_STATE_PRESSED || g_pSessionLockManager->isSessionLocked())
                    return;
                lastUserMs = nowMs();
                if (activities.empty())
                    return;
                PROTO::focusGrab->clearAgentGrabs(g_pSeatManager->m_state.pointerFocus.lock());
                const auto window = windowUnderPointer();
                for (auto& entry : activities) {
                    if (window && entry.window == window && nowMs() < entry.activeUntil)
                        triggerTakeover(entry, "mouse");
                }
            });
            [[maybe_unused]] static const auto keyListener = events.input.keyboard.key.listen([](IKeyboard::SKeyEvent ev, Event::SCallbackInfo&) {
                if (ev.state != WL_KEYBOARD_KEY_STATE_PRESSED || g_pSessionLockManager->isSessionLocked())
                    return;
                const auto now = nowMs();
                lastKeyMs      = now;
                lastUserMs     = now;
                if (ev.keycode == KEY_ESC)
                    clearMarks();
                if (ev.keycode != KEY_ESC || now - std::exchange(lastEscMs, now) > DOUBLE_ESC_MS)
                    return;
                for (auto& entry : activities) {
                    if (now < entry.activeUntil)
                        triggerTakeover(entry, "esc");
                }
            });
        }

        bool available(const PHLWINDOW& window) {
            return window && window->mapped() && !window->isHidden() && !shielded(window) && g_pHyprRenderer->shouldRenderWindow(window);
        }

        // Nobody sees the windows on this display: it is off, or it shows the lock screen.
        bool unseen(const PHLMONITOR& monitor) {
            return !monitor->m_dpmsStatus || g_pSessionLockManager->isSessionLocked();
        }

        // A window draws again once its display has shown the last frame. For an unseen window nothing says so but this.
        void drawUnseen() {
            const auto now = Time::steadyNow();
            for (const auto& monitor : State::monitorState()->monitors()) {
                if (!unseen(monitor))
                    continue;
                if (!monitor->m_dpmsStatus)
                    monitor->m_events.presented.emit(now);
                g_pHyprRenderer->sendFrameEventsToWorkspace(monitor, monitor->m_activeWorkspace, now);
                g_pHyprRenderer->sendFrameEventsToWorkspace(monitor, monitor->m_activeSpecialWorkspace, now);
            }
            if (nowMs() < drawUntil)
                drawTimer->updateTimeout(std::chrono::milliseconds(DRAW_STEP_MS));
        }

        // Keeps unseen windows drawing for as long as a picture of them is good. Returns whether they had stopped.
        bool keepDrawing() {
            if (std::ranges::none_of(State::monitorState()->monitors(), unseen))
                return false;
            const auto now     = nowMs();
            const bool stopped = now >= drawUntil;
            drawUntil          = now + FRAME_TTL;
            if (stopped) {
                if (!drawTimer) {
                    drawTimer = makeShared<CEventLoopTimer>(std::nullopt, [](SP<CEventLoopTimer>, void*) { drawUnseen(); }, nullptr);
                    g_pEventLoopManager->addTimer(drawTimer);
                }
                drawUnseen();
            }
            return stopped;
        }

        std::expected<Scene, std::string> sceneOf(const PHLWINDOW& window, const PHLMONITOR& monitor) {
            if (!monitor || !monitor->m_output || monitor->isMirror() || monitor->m_cursorZoom->value() != 1.F || !std::isfinite(monitor->m_scale) || monitor->m_scale <= 0)
                return std::unexpected("There is no usable display");
            const auto geometry = window ? window->getWindowMainSurfaceBox() : monitor->logicalBox();
            if (window && geometry != window->geometricBox(Desktop::View::IGeometric::GEOMETRIC_GOAL))
                return std::unexpected("The window is still moving; observe again");
            const auto pixels = window ? (geometry.size() * monitor->m_scale).round() : monitor->m_transformedSize;
            if (!(pixels.x >= 1 && pixels.y >= 1 && pixels.x <= MAX_WINDOW && pixels.y <= MAX_WINDOW))
                return std::unexpected("The picture exceeds the visual frame bounds");
            return Scene{window, monitor, geometry, pixels};
        }

        std::vector<uint8_t> readPixels(const Scene& scene, Region region, const Vector2D& size) {
            using Render::GL::g_pHyprOpenGL;
            if (g_pHyprRenderer->type() != Render::IHyprRenderer::RT_GL || !g_pHyprOpenGL)
                return {};
            auto frame = dynamicPointerCast<Render::GL::CGLFramebuffer>(scene.window ? g_pHyprRenderer->renderVisualWindow(scene.window, scene.monitor, scene.pixels) :
                                                                                       g_pHyprRenderer->renderVisualMonitor(scene.monitor));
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

        // Compares the 32x32 pixels around the target. A caret, hover or animation may differ there;
        // another dialog or page in the same place may not.
        bool unchanged(const Frame& frame, const std::vector<uint8_t>& live, uint32_t x, uint32_t y) {
            if (live.size() != frame.rgba.size())
                return false;
            const auto     width = static_cast<uint32_t>(frame.size.x);
            const uint32_t x0    = x > 16 ? x - 16 : 0;
            const uint32_t y0    = y > 16 ? y - 16 : 0;
            const uint32_t x1    = std::min(width, x + 16);
            const uint32_t y1    = std::min(static_cast<uint32_t>(frame.size.y), y + 16);
            size_t         other = 0;
            for (uint32_t row = y0; row < y1; ++row) {
                for (uint32_t column = x0; column < x1; ++column) {
                    const size_t at = (static_cast<size_t>(row) * width + column) * 4;
                    other += std::abs(live[at] - frame.rgba[at]) + std::abs(live[at + 1] - frame.rgba[at + 1]) + std::abs(live[at + 2] - frame.rgba[at + 2]) > 72;
                }
            }
            return other * 4 <= static_cast<size_t>(x1 - x0) * (y1 - y0);
        }

        // Where text and shapes have their edges. Hovering or selecting keeps them; other content does not.
        std::vector<bool> outlineOf(const std::vector<uint8_t>& rgba, uint32_t width, const Region& area) {
            const auto        light = [&](size_t at) { return rgba[4 * at] * 2 + rgba[4 * at + 1] * 5 + rgba[4 * at + 2]; };
            std::vector<bool> outline;
            outline.reserve(static_cast<size_t>(area.width) * area.height);
            for (uint32_t row = area.y; row < area.y + area.height; ++row) {
                for (uint32_t column = area.x; column < area.x + area.width; ++column) {
                    const size_t at = static_cast<size_t>(row) * width + column;
                    outline.push_back(column > 0 && std::abs(light(at) - light(at - 1)) > 320);
                }
            }
            return outline;
        }

        bool sameContent(const std::vector<bool>& before, const std::vector<bool>& now) {
            size_t edges = 0, kept = 0;
            for (size_t i = 0; i < before.size() && i < now.size(); ++i) {
                edges += before[i];
                kept += before[i] && now[i];
            }
            return before.size() == now.size() && kept * 2 >= edges;
        }

        CBox boxOf(const Mark& mark, const PHLWINDOW& window) {
            return window ? mark.area.copy().translate(window->getWindowMainSurfaceBox().pos()) : mark.area;
        }

        // The content under a mark now; none while its window moves or cannot be drawn.
        std::vector<bool> contentUnder(const Mark& mark) {
            const auto window = mark.window.lock();
            const auto scene  = sceneOf(window, window ? window->m_monitor.lock() : State::monitorState()->query().vec(mark.area.middle()).run());
            if (!scene)
                return {};
            const auto scale = scene->monitor->m_scale;
            const auto area  = boxOf(mark, window).translate(-scene->geometry.pos()).scale(scale).round().intersection(CBox{{}, scene->pixels});
            if (area.w < 1 || area.h < 1)
                return {};
            const Region   region{static_cast<uint32_t>(area.x), static_cast<uint32_t>(area.y), static_cast<uint32_t>(area.w), static_cast<uint32_t>(area.h)};
            const auto     factor = std::min(1.0, MARK_PICTURE / std::max(area.w, area.h));
            const Vector2D size{std::max(1.0, std::round(area.w * factor)), std::max(1.0, std::round(area.h * factor))};
            const auto     pixels = readPixels(*scene, region, size);
            if (pixels.empty())
                return {};
            return outlineOf(pixels, size.x, {0, 0, static_cast<uint32_t>(size.x), static_cast<uint32_t>(size.y)});
        }

        // Tells the shell when a mark moved with its window, or something covers what it is about.
        void placeMark(Mark& mark) {
            if (mark.area.empty())
                return;
            const auto window = mark.window.lock();
            auto       place  = std::format("hide,{}", mark.id);
            if (!mark.attached || available(window)) {
                const auto box     = boxOf(mark, window);
                const auto monitor = State::monitorState()->query().vec(box.middle()).run();
                if (monitor && (!mark.attached || g_pInputManager->visualHitAt(box.middle()).window == window))
                    place = std::format("at,{},{},{:.1f},{:.1f}", mark.id, monitor->m_name, box.x - monitor->m_position.x, box.y - monitor->m_position.y);
            }
            if (place != mark.place)
                emitCanvasEvent(mark.place = std::move(place));
        }

        // Scrolling changes everything in a window, so one mark per window and turn tells whether
        // to look at the others too.
        void checkMarks() {
            static size_t turn = 0;
            ++turn;
            markCheck          = false;
            const auto changed = [](const Mark& mark) {
                if (mark.outline.empty() || mark.place.starts_with("hide"))
                    return false;
                const auto now = contentUnder(mark);
                return !now.empty() && !sameContent(mark.outline, now);
            };
            std::vector<PHLWINDOWREF> suspects;
            for (size_t i = 0; i < marks.size(); ++i) {
                const auto same   = [&](const Mark& mark) { return mark.window == marks[i].window; };
                const auto before = std::count_if(marks.begin(), marks.begin() + i, same);
                if (turn % std::ranges::count_if(marks, same) == static_cast<size_t>(before) && changed(marks[i]))
                    suspects.push_back(marks[i].window);
            }
            if (suspects.empty())
                return;
            std::erase_if(marks, [&](const Mark& mark) {
                if (!std::ranges::contains(suspects, mark.window) || !changed(mark))
                    return false;
                emitCanvasEvent(std::format("gone,{}", mark.id));
                return true;
            });
        }

        void watchMarks() {
            auto&                              events = Event::bus()->m_events;
            [[maybe_unused]] static const auto frameListener = events.render.pre.listen([](PHLMONITOR) {
                if (marks.empty())
                    return;
                std::ranges::for_each(marks, placeMark);
                if (std::exchange(markCheck, true))
                    return;
                if (!markTimer) {
                    markTimer = makeShared<CEventLoopTimer>(std::nullopt, [](SP<CEventLoopTimer>, void*) { checkMarks(); }, nullptr);
                    g_pEventLoopManager->addTimer(markTimer);
                }
                markTimer->updateTimeout(std::chrono::milliseconds(MARK_CHECK_MS));
            });
            [[maybe_unused]] static const auto windowListener = events.window.close.listen([](PHLWINDOW window) {
                std::erase_if(marks, [&](const auto& mark) {
                    if (mark.window != window)
                        return false;
                    emitCanvasEvent(std::format("gone,{}", mark.id));
                    return true;
                });
            });
            // The shell closes its layer once it has nothing left to show.
            [[maybe_unused]] static const auto layerListener = events.layer.closed.listen([](PHLLS layer) {
                if (layer->m_namespace.contains("yuos-agent-canvas"))
                    clearMarks();
            });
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

        // A sharp JPEG: a third of the size of a PNG, and ten times as fast to write.
        std::string encode(std::vector<uint8_t>& rgba, uint32_t width, uint32_t height) {
            struct Errors {
                jpeg_error_mgr base;
                std::jmp_buf   failed;
            } errors;
            jpeg_compress_struct jpeg;
            unsigned char*       bytes  = nullptr;
            unsigned long        length = 0;
            jpeg.err                    = jpeg_std_error(&errors.base);
            errors.base.error_exit      = [](j_common_ptr info) { std::longjmp(reinterpret_cast<Errors*>(info->err)->failed, 1); };
            if (setjmp(errors.failed)) {
                jpeg_destroy_compress(&jpeg);
                free(bytes);
                return {};
            }
            jpeg_create_compress(&jpeg);
            jpeg_mem_dest(&jpeg, &bytes, &length);
            jpeg.image_width      = width;
            jpeg.image_height     = height;
            jpeg.input_components = 4;
            jpeg.in_color_space   = JCS_EXT_RGBX;
            jpeg_set_defaults(&jpeg);
            jpeg_set_quality(&jpeg, 80, TRUE);
            jpeg.comp_info[0].h_samp_factor = jpeg.comp_info[0].v_samp_factor = 1; // small coloured text stays readable
            jpeg_start_compress(&jpeg, TRUE);
            while (jpeg.next_scanline < height) {
                JSAMPROW row = rgba.data() + static_cast<size_t>(jpeg.next_scanline) * width * 4;
                jpeg_write_scanlines(&jpeg, &row, 1);
            }
            jpeg_finish_compress(&jpeg);
            jpeg_destroy_compress(&jpeg);
            auto image = base64({reinterpret_cast<const char*>(bytes), length});
            free(bytes);
            return image;
        }

        // Gives the keyboard to where the Agent clicked, unless the user is typing somewhere else.
        std::optional<std::string> focusForKeys(const PHLWINDOW& selected) {
            const auto window = selected ? selected : lastPress.window.lock();
            const auto layer  = window ? nullptr : lastPress.layer.lock();
            const auto view   = window ? window->wlSurface() : layer ? layer->wlSurface() : nullptr;
            const auto target = view ? view->resource() : nullptr;
            if (!target)
                return "Click where the keys should go first";
            if ((window && shielded(window)) || (layer && shielded(layer)))
                return "Only the user may answer this dialog; ask the user";
            // Behind the lock screen nobody else types, and the keyboard itself never leaves the lock screen.
            if (g_pSessionLockManager->isSessionLocked()) {
                if (window) {
                    window->activate(true);
                    g_pXWaylandManager->activateWindow(window, true);
                }
                g_pSeatManager->setAgentKeyboardFocus(target);
                return std::nullopt;
            }
            if (g_pInputManager->m_forcedFocus || !g_pInputManager->getKeysFromAllKBs().empty() || g_pSeatManager->m_seatGrab)
                return "Input is busy or grabbed; no key was sent";
            if (window && selected && Desktop::focusState()->window() != window)
                return "The window does not hold keyboard focus; no key was sent";

            const auto holds = [&] {
                const auto focus = g_pSeatManager->m_state.keyboardFocus.lock();
                return focus && g_pSeatManager->m_state.keyboardFocusResource && focus->client() == target->client();
            };
            if (window ? Desktop::focusState()->window() != window || !holds() : g_pSeatManager->m_state.keyboardFocus != target) {
                if (!selected && nowMs() - lastKeyMs < USER_TYPING_MS)
                    return "The user is typing in another place; no key was sent";
                if (layer && !layer->m_keyboardInteractivity)
                    return "This part of the desktop takes no keyboard input";
                if (layer)
                    Desktop::focusState()->rawSurfaceFocus(target);
                else if (selected)
                    g_pSeatManager->setKeyboardFocus(target);
                else
                    window->activate(true);
            }
            if (!holds())
                return "The target does not take keyboard focus; no key was sent";
            // The shell draws its password and permission dialogs in the same client as the bar.
            const auto focus = Desktop::View::CWLSurface::fromResource(g_pSeatManager->m_state.keyboardFocus.lock());
            const auto above = focus ? Desktop::View::CLayerSurface::fromView(focus->view()) : nullptr;
            if (above && shielded(above))
                return "Only the user may answer this dialog; ask the user";
            return std::nullopt;
        }

        // Sends one key chord to the focused client only; physical keys and grabs win.
        std::optional<std::string> pressKeys(const PHLWINDOW& window, const std::string& chord) {
            if (const auto no = focusForKeys(window))
                return no;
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
            if (g_pSessionLockManager->isSessionLocked()) {
                g_pSeatManager->sendAgentKey(time, keycode - 8, mods, previous.locked, previous.group);
                return std::nullopt;
            }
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

        // Sends the mouse to where the Agent is about to act and returns how long that takes.
        std::expected<uint32_t, std::string> pointAt(const YuOsDesktopRequest& request, const PHLWINDOW& window, const std::string& step) {
            std::optional<Frame> frame;
            std::optional<CBox>  box;
            Vector2D             point;
            PHLMONITOR           monitor;
            if (!request.width && request.x == YUOS_POINTER_PIXEL) {
                const auto found = std::ranges::find_if(frames, [&](const auto& entry) { return entry.window == window && entry.observation == step; });
                if (found == frames.end() || nowMs() >= found->expires)
                    return std::unexpected("The observation was replaced or already used; observe again");
                frame = std::move(*found);
                frames.erase(found);
                const auto& monitors = State::monitorState()->monitors();
                const auto  output   = std::ranges::find_if(monitors, [&](const auto& entry) { return entry->m_id == frame->monitor; });
                const auto  scene    = sceneOf(window, output == monitors.end() ? nullptr : *output);
                if (!scene)
                    return std::unexpected(scene.error());
                if (!frame->shows(*scene) || request.to_x >= frame->size.x || request.to_y >= frame->size.y ||
                    !unchanged(*frame, readPixels(*scene, frame->region, frame->size), request.to_x, request.to_y))
                    return std::unexpected("The picture changed; observe again");
                monitor = scene->monitor;
                point   = frame->pointAt(request.to_x, request.to_y);
            } else {
                monitor = window ? window->m_monitor.lock() : nullptr;
                if (!monitor)
                    return std::unexpected("The window is not on a display");
                const auto geometry = window->getWindowMainSurfaceBox();
                const auto outer    = window->getWindowBoxUnified(Desktop::View::RESERVED_EXTENTS);
                if (request.width)
                    box = CBox{geometry.x + request.x, geometry.y + request.y, static_cast<double>(request.width), static_cast<double>(request.height)}.intersection(geometry);
                if (box && box->empty())
                    box.reset();
                // The compositor title bar and the App-drawn ones share this height and caption button width.
                if (box && request.count)
                    point = geometry.pos() + Vector2D{static_cast<double>(request.to_x), static_cast<double>(request.to_y)};
                else if (box) // Rests on the lower right of a control so its text stays readable.
                    point = box->pos() + Vector2D{box->w * 0.74, box->h * (box->w > 200 ? 0.6 : 0.7)};
                else if (!request.width && request.x == YUOS_POINTER_TITLE)
                    point = {outer.x + outer.w / 2.0, outer.y + 16.0};
                else if (!request.width && request.x == YUOS_POINTER_CLOSE)
                    point = {outer.x + outer.w - 23.0, outer.y + 16.0};
                else
                    point = caretPoint(window, geometry);
            }

            const auto hit    = hitAt(point);
            const auto below  = window ? window : hit.window;
            auto&      mouse  = freeMouse(monitor);
            mouse.window      = below;
            mouse.client      = window && window->wlSurface()->resource() ? window->wlSurface()->resource()->client() : hit.surface ? hit.surface->client() : nullptr;
            mouse.step        = step;
            mouse.frame       = std::move(frame);
            markActive(below);
            if (below)
                activityOf(below).spot = point - below->getWindowMainSurfaceBox().pos();
            return fly(mouse, point);
        }

        std::expected<MarkReply, std::string> addMark(const YuOsDesktopRequest& request, const PHLWINDOW& selected, PHLMONITOR monitor, const std::string& observation) {
            watchMarks();
            Mark mark{.id = ++lastMark};
            if (request.width && request.count) {
                mark.window = selected;
                mark.area   = CBox{static_cast<double>(request.x), static_cast<double>(request.y), static_cast<double>(request.width), static_cast<double>(request.height)}.intersection(
                    CBox{{}, selected->getWindowMainSurfaceBox().size()});
            } else if (request.width) {
                const auto frame = std::ranges::find_if(frames, [&](const auto& entry) { return entry.window == selected && entry.observation == observation; });
                if (frame == frames.end() || nowMs() >= frame->expires)
                    return std::unexpected("The observation was replaced or already used; observe again");
                const auto& monitors = State::monitorState()->monitors();
                const auto  output   = std::ranges::find_if(monitors, [&](const auto& entry) { return entry->m_id == frame->monitor; });
                const auto  scene    = sceneOf(selected, output == monitors.end() ? nullptr : *output);
                if (!scene)
                    return std::unexpected(scene.error());
                const auto width = static_cast<uint32_t>(frame->size.x), height = static_cast<uint32_t>(frame->size.y);
                if (request.x >= width || request.y >= height)
                    return std::unexpected("The mark lies outside of the picture");
                const Region area{request.x, request.y, std::min(request.width, width - request.x), std::min(request.height, height - request.y)};
                const auto   live = frame->shows(*scene) ? readPixels(*scene, frame->region, frame->size) : std::vector<uint8_t>{};
                if (live.size() != frame->rgba.size() || !sameContent(outlineOf(frame->rgba, width, area), outlineOf(live, width, area)))
                    return std::unexpected("The picture changed; observe again");
                const Vector2D zoom = Vector2D{frame->region.width / frame->size.x, frame->region.height / frame->size.y} / frame->scale;
                const CBox     box{frame->geometry.pos() + Vector2D{static_cast<double>(frame->region.x), static_cast<double>(frame->region.y)} / frame->scale +
                                   Vector2D{static_cast<double>(area.x), static_cast<double>(area.y)} * zoom,
                               Vector2D{static_cast<double>(area.width), static_cast<double>(area.height)} * zoom};
                mark.window = selected ? selected : hitAt(box.middle()).window;
                mark.area   = box;
                if (const auto window = mark.window.lock())
                    mark.area.translate(-window->getWindowMainSurfaceBox().pos());
            }
            const auto window = mark.window.lock();
            mark.attached     = !!window;
            if (window && shielded(window))
                return std::unexpected("This window is for the user only");
            const auto box = boxOf(mark, window);
            if (!mark.area.empty()) {
                monitor      = State::monitorState()->query().vec(box.middle()).run();
                mark.outline = contentUnder(mark);
            }
            if (!monitor || (request.width && mark.area.empty()))
                return std::unexpected("There is nothing on a display to mark");

            MarkReply result{.mark = mark.id, .output = monitor->m_name};
            const auto local = [&](const CBox& from) { return std::array{from.x - monitor->m_position.x, from.y - monitor->m_position.y, from.w, from.h}; };
            if (!mark.area.empty())
                result.area = local(box);
            if (window)
                result.window = local(window->getWindowMainSurfaceBox());
            if (marks.size() >= MAX_MARKS) {
                emitCanvasEvent(std::format("gone,{}", marks.front().id));
                marks.erase(marks.begin());
            }
            placeMark(marks.emplace_back(std::move(mark)));
            result.shown = !marks.back().place.starts_with("hide");
            return result;
        }

        // Uses the mouse where `pointAt` brought it, and returns how long the action takes.
        std::expected<uint32_t, std::string> act(const YuOsDesktopRequest& request, const std::string& step) {
            const auto found = std::ranges::find_if(mice, [&](const auto& mouse) { return mouse.step == step; });
            if (found == mice.end())
                return std::unexpected("The mouse is somewhere else by now; observe again");
            auto& mouse = *found;
            mouse.step.clear();
            if (mouse.flying) {
                mouse.flying = false;
                placeMouse(mouse, mouse.to);
            }
            const auto now   = nowMs();
            const auto after = [&](uint64_t delay, std::function<void(Mouse&)> run) { mouse.script.emplace_back(now + delay, std::move(run)); };
            uint32_t   total = 0;
            markActive(mouse.window.lock());
            g_pSeatManager->setAgentPointerBusy(mouse.id, true);

            if (request.x == YUOS_MOUSE_CLICK) {
                const auto button = request.button;
                if (const auto no = press(mouse, button))
                    return std::unexpected(*no);
                for (uint32_t i = 0; i < request.count; ++i) {
                    if (i)
                        after(i * MOUSE_REPEAT_MS, [button](Mouse& self) { press(self, button); });
                    after(i * MOUSE_REPEAT_MS + MOUSE_PRESS_MS, release);
                }
                total = (request.count - 1) * MOUSE_REPEAT_MS + MOUSE_PRESS_MS;
            } else if (request.x == YUOS_MOUSE_DRAG) {
                if (!mouse.frame || request.to_x >= mouse.frame->size.x || request.to_y >= mouse.frame->size.y)
                    return std::unexpected("Drag inside the observed picture");
                const auto end = mouse.frame->pointAt(request.to_x, request.to_y);
                if (const auto no = press(mouse, BTN_LEFT, true))
                    return std::unexpected(*no);
                const auto way = fly(mouse, end);
                mouse.flying   = false;
                after(MOUSE_HOLD_MS, [end](Mouse& self) { fly(self, end); });
                // Rests on the target for a moment, so it can react before the button is let go.
                total = MOUSE_HOLD_MS + way + 2 * MOUSE_HOLD_MS;
                after(total, release);
            } else if (request.x == YUOS_MOUSE_SCROLL) {
                if (const auto hit = target(mouse); !hit)
                    return std::unexpected(hit.error());
                const auto notches = std::max(std::abs(request.scroll_x), std::abs(request.scroll_y));
                for (int i = 0; i < notches; ++i) {
                    after(i * MOUSE_NOTCH_MS, [i, x = request.scroll_x, y = request.scroll_y](Mouse& self) {
                        for (const auto& [axis, amount] : {std::pair{WL_POINTER_AXIS_VERTICAL_SCROLL, y}, std::pair{WL_POINTER_AXIS_HORIZONTAL_SCROLL, x}}) {
                            if (const int sign = (amount > 0) - (amount < 0); i < std::abs(amount))
                                g_pSeatManager->agentPointerAxis(self.id, eventTime(), axis, WHEEL_NOTCH * sign, 120 * sign);
                        }
                    });
                }
                total = notches * MOUSE_NOTCH_MS;
            } else
                return std::unexpected("Unknown mouse action");
            mouse.idleAt = now + total + MOUSE_IDLE_MS;
            wakeMice();
            return total;
        }
    }

    bool visualReady(const PHLWINDOW& window) {
        return g_pHyprRenderer && g_pHyprRenderer->type() == Render::IHyprRenderer::RT_GL && available(window);
    }

    std::string desktopVisual(const YuOsDesktopRequest& request, const PHLWINDOW& window) {
        watchInput();
        const auto now   = nowMs();
        const auto taken = std::ranges::find_if(activities, [&](const auto& entry) { return now < entry.takenUntil && (!request.identifier || entry.window == window); });
        if (taken != activities.end())
            return refuse(taken->reason);
        if (request.identifier && !visualReady(window))
            return refuse("The selected window is not visible or permits no visual access");
        if (now >= request.expires_ms)
            return refuse("The request expired; nothing was done");
        if (!g_pCompositor->m_sessionActive)
            return refuse("Another user has the screen now");
        const bool stale       = keepDrawing();
        const auto observation = std::string(reinterpret_cast<const char*>(request.observation));

        if (request.kind == YUOS_DESKTOP_VISUAL_POINT || request.kind == YUOS_DESKTOP_VISUAL_MOUSE) {
            const auto duration = request.kind == YUOS_DESKTOP_VISUAL_POINT ? pointAt(request, window, observation) : act(request, observation);
            return duration ? reply(Reply{.ok = true, .duration_ms = *duration}) : refuse(duration.error());
        }
        if (request.kind == YUOS_DESKTOP_VISUAL_KEY) {
            const std::string keys(reinterpret_cast<const char*>(request.keys), strnlen(reinterpret_cast<const char*>(request.keys), sizeof(request.keys)));
            markActive(window ? window : lastPress.window.lock());
            emitCursorEvent("key," + keys);
            const auto no = pressKeys(window, keys);
            return no ? refuse(*no) : reply(Reply{.ok = true});
        }

        PHLMONITOR monitor = window ? window->m_monitor.lock() : Desktop::focusState()->monitor();
        if (const std::string name(reinterpret_cast<const char*>(request.workspace)); !window && !name.empty()) {
            const auto& monitors = State::monitorState()->monitors();
            const auto  named    = std::ranges::find_if(monitors, [&](const auto& entry) { return entry->m_name == name; });
            monitor              = named == monitors.end() ? nullptr : *named;
        }
        if (request.kind == YUOS_DESKTOP_VISUAL_MARK) {
            if (g_pSessionLockManager->isSessionLocked())
                return refuse("The screen is locked, so nobody would see this; say it in the conversation instead");
            const auto mark = addMark(request, window, monitor, observation);
            return mark ? reply(*mark) : refuse(mark.error());
        }
        const auto scene = sceneOf(window, monitor);
        if (!scene)
            return refuse(scene.error());
        dropFrames(window);
        const auto   width  = static_cast<uint32_t>(scene->pixels.x);
        const auto   height = static_cast<uint32_t>(scene->pixels.y);
        const Region region = request.width ? Region{request.x, request.y, request.width, request.height} : Region{0, 0, width, height};
        if (!region.width || !region.height || region.width > width || region.height > height || region.x > width - region.width || region.y > height - region.height)
            return refuse("The requested crop lies outside the picture");

        markActive(window);
        emitCursorEvent("active," + (window ? std::to_string(window->metadata().stableID()) : std::string{}));

        const auto     factor = std::min(1.0, static_cast<double>(MAX_PICTURE) / std::max(region.width, region.height));
        const Vector2D size{std::max(1.0, std::round(region.width * factor)), std::max(1.0, std::round(region.height * factor))};
        auto           pixels = readPixels(*scene, region, size);
        if (pixels.empty())
            return refuse("The compositor could not read this picture");
        auto image = encode(pixels, size.x, size.y);
        if (image.empty())
            return refuse("The compositor could not encode this picture");
        frames.emplace_back(Frame{window, scene->monitor->m_id, scene->monitor->m_transform, scene->monitor->m_scale, scene->geometry, scene->pixels, region, size, observation,
                                  nowMs() + FRAME_TTL, std::move(pixels)});
        const auto user = ((g_pInputManager->getMouseCoordsInternal() - scene->geometry.pos()) * scene->monitor->m_scale - Vector2D{static_cast<double>(region.x), static_cast<double>(region.y)}) *
            Vector2D{size.x / region.width, size.y / region.height};
        const bool seen = CBox{{}, size}.containsPoint(user);
        return reply(Reply{.ok            = true,
                           .image         = std::move(image),
                           .width         = static_cast<uint32_t>(size.x),
                           .height        = static_cast<uint32_t>(size.y),
                           .window_width  = width,
                           .window_height = height,
                           .origin_x      = region.x,
                           .origin_y      = region.y,
                           .user_x        = seen ? static_cast<int32_t>(user.x) : -1,
                           .user_y        = seen ? static_cast<int32_t>(user.y) : -1,
                           .stale         = stale});
    }
}
