// SPDX-License-Identifier: GPL-3.0-only

#include "Hyprland.hpp"
#include "MacScroll.hpp"
#include "../hyprland/src/desktop/state/ViewState.hpp"
#include "../hyprland/src/desktop/view/window/Window.hpp"
#include "../hyprland/src/desktop/view/window/WindowMetadata.hpp"
#include "../hyprland/src/desktop/view/window/WindowPresentation.hpp"
#include "../hyprland/src/event/EventBus.hpp"
#include "../hyprland/src/helpers/time/Time.hpp"
#include "../hyprland/src/managers/SeatManager.hpp"
#include "../hyprland/src/managers/input/InputManager.hpp"
#include "../hyprland/src/output/Monitor.hpp"
#include "../hyprland/src/pointer/PointerManager.hpp"
#include "../hyprland/src/protocols/InputCapture.hpp"
#include "../hyprland/src/protocols/core/Compositor.hpp"
#include "../hyprland/src/protocols/core/Seat.hpp"
#include "../hyprland/src/state/MonitorState.hpp"
#include <aquamarine/input/Input.hpp>
#include <fstream>
#include <iterator>
#include <libinput.h>

namespace YuOs {
    namespace {
        // What a toolkit makes of the distance it gets. Apps made for Yu OS scroll by exactly that distance.
        struct SToolkit {
            double gain = 1;
            // It starts inertia of its own when the fingers lift, or has swipe gestures, like going back a page, that wait for that.
            bool coasts = false;
            // How that inertia slows down, in pixels/s², if it goes much further than ours.
            double braking = 0;
        };

        // Chromium's PhysicsBasedFlingCurve on Linux: 27.559 inches/s², always at 96 pixels per inch.
        constexpr double CHROMIUM_BRAKING = 27.559 * 96;

        // By a file the process has mapped. The order matters: Chromium loads GTK, and Firefox is built on it.
        constexpr auto TOOLKITS = std::to_array<std::pair<std::string_view, SToolkit>>({
            {"/libQt6WebEngineCore.so", {6}},
            {"/libQt5WebEngineCore.so", {6}},
            {"/chrome_100_percent.pak", {12, true, CHROMIUM_BRAKING}}, // Chromium, Electron and CEF
            {"/libxul.so", {4, true}},                                 // Firefox and Thunderbird
            {"/libwebkit2gtk-", {4, true}},
            {"/libgtk-4.so", {2.5, true}},
            {"/libgtk-3.so", {8.5, true}}, // (page height)^(2/3) / 10, here for a page of about 800
            {"/libQt6Quick.so", {1}},
            {"/libQt5Quick.so", {1}},
            {"/libQt6Widgets.so", {6}},
            {"/libQt5Widgets.so", {6}},
        });

        // X11 has no pixels here, only wheel notches: XWayland makes one of every 10.
        constexpr double X11_GAIN = 10;
        // How far a client looks back for the speed of its own inertia: three events in Chromium, up to 150 ms in others.
        constexpr int    LAST_EVENTS = 3;
        constexpr double LAST_MS     = 160;
        constexpr double STALL_MS    = 250;

        class CTouchpadScroll {
          public:
            bool onAxis(IPointer::SAxisEvent& event, const SP<IPointer>& device, double speed);

          private:
            enum ePhase : uint8_t {
                PHASE_IDLE,
                PHASE_FINGERS,
                PHASE_COASTING,
                PHASE_ENDING, // for clients with their own inertia, which start it at the speed of the last events
            };

            void     lift();
            void     tick();
            void     interrupt();
            void     end(double way = 0);
            void     stop();
            void     send(const CMacScroll::Distance& distance);
            void     nextFrame();
            bool     focused() const;
            bool     sideways() const;

            SToolkit toolkit(const SP<CWLSurfaceResource>& surface);

            CMacScroll                         m_scroll;
            ePhase                             m_phase = PHASE_IDLE;
            WP<CWLSurfaceResource>             m_surface;
            bool                               m_x11 = false;
            SToolkit                           m_toolkit;
            CMacScroll::Distance               m_travel{};   // of the fingers, since they came down
            std::array<bool, 2>                m_scrolled{}; // the axes that still need a stop
            double                             m_sentMs = 0, m_endMs = 0;
            int                                m_lastEvents = 0;
            double                             m_way        = 0; // that the inertia of the client has to go

            PHLMONITORREF                      m_monitor;
            CHyprSignalListener                m_frame;
            WP<IPointer>                       m_device;
            std::array<CHyprSignalListener, 5> m_touches;
        };

        // The clock of the input events, which starts over after 2^32 ms.
        double nowMs() {
            return std::fmod(std::chrono::duration<double, std::milli>(Time::steadyNow().time_since_epoch()).count(), 0x1p32);
        }

        // libinput reports finger travel in its own unit, scaled by the pointer speed when pointer acceleration is off.
        double unitsPerInch(const SP<IPointer>& device) {
            const auto handle = device->aq() ? device->aq()->getLibinputHandle() : nullptr;
            const bool flat   = handle && libinput_device_config_accel_get_profile(handle) == LIBINPUT_CONFIG_ACCEL_PROFILE_FLAT;
            return 1000 * 0.2968 * (flat ? std::max(0.005, 1 + libinput_device_config_accel_get_speed(handle)) : 0.9);
        }

        // Zooming and similar shortcuts end with the fingers.
        bool shortcutHeld() {
            return !!(g_pInputManager->getModsFromAllKBs() & (Input::HL_MODIFIER_CTRL | Input::HL_MODIFIER_ALT | Input::HL_MODIFIER_META));
        }

        // Replaces the finger travel with the distance to scroll. Returns false for a lift, which is answered later.
        bool CTouchpadScroll::onAxis(IPointer::SAxisEvent& event, const SP<IPointer>& device, double speed) {
            if (event.delta == 0) {
                if (m_phase == PHASE_FINGERS)
                    lift();
                return false;
            }

            if (m_device != device) {
                const auto touched = [this](const auto&) { interrupt(); };
                m_device           = device;
                m_touches          = {
                    device->m_pointerEvents.holdBegin.listen(touched),  device->m_pointerEvents.motion.listen(touched),     device->m_pointerEvents.button.listen(touched),
                    device->m_pointerEvents.swipeBegin.listen(touched), device->m_pointerEvents.pinchBegin.listen(touched),
                };
            }

            if (!focused()) {
                m_surface  = g_pSeatManager->m_state.pointerFocus;
                m_toolkit  = m_surface ? toolkit(m_surface.lock()) : SToolkit{};
                m_scrolled = {};
                m_phase    = PHASE_IDLE;
            }

            if (m_phase != PHASE_FINGERS)
                m_travel = {};
            m_phase = PHASE_FINGERS;

            const size_t axis   = event.axis == WL_POINTER_AXIS_HORIZONTAL_SCROLL;
            const double counts = event.delta / unitsPerInch(device) * CMacScroll::COUNTS_PER_INCH;
            m_travel[axis] += std::abs(counts);
            m_scrolled[axis] = true;
            m_sentMs         = nowMs();

            // The ends of the slider in Settings, 2^-5 and 2^5, are the ends of the one in macOS, and 1 is its default.
            m_scroll.setSpeed(CMacScroll::DEFAULT_SPEED * std::pow(CMacScroll::MAX_SPEED / CMacScroll::DEFAULT_SPEED, std::log2(speed) / 5));
            event.delta = m_scroll.move(axis, counts, event.timeMs) / m_toolkit.gain;
            return true;
        }

        void CTouchpadScroll::lift() {
            m_phase = PHASE_COASTING;
            m_scroll.lift(nowMs());
            if (!focused())
                m_phase = PHASE_IDLE;
            else if (shortcutHeld() || (m_toolkit.coasts && sideways() && m_toolkit.braking == 0))
                stop();
            else if (m_toolkit.coasts && sideways())
                end(CMacScroll{m_scroll}.coast(m_sentMs + 10'000).value_or(CMacScroll::Distance{})[1]);
            else
                nextFrame();
        }

        void CTouchpadScroll::tick() {
            if (m_phase != PHASE_COASTING && m_phase != PHASE_ENDING)
                return;

            const double now    = nowMs();
            const double passed = now - std::exchange(m_sentMs, now);
            if (!focused() || PROTO::inputCapture->isCaptured()) {
                m_phase = PHASE_IDLE;
                return;
            }

            if (m_phase == PHASE_COASTING) {
                const auto distance = passed > STALL_MS || shortcutHeld() ? std::nullopt : m_scroll.coast(now);
                if (!distance) {
                    end();
                    return;
                }
                send({(*distance)[0] / m_toolkit.gain, (*distance)[1] / m_toolkit.gain});
            } else if (m_lastEvents > 0) {
                --m_lastEvents;
                const double         way  = std::abs(m_way);
                const double         step = std::min(way, std::sqrt(2 * m_toolkit.braking * way) * passed / 1000);
                CMacScroll::Distance distance{};
                distance[sideways()] = std::copysign(std::max(step / m_toolkit.gain, 1 / 256.0), m_way);
                m_way                = std::copysign(way - step, m_way);
                send(distance);
            } else if (m_toolkit.braking != 0 || now - m_endMs > LAST_MS) {
                stop();
                return;
            }
            nextFrame();
        }

        // The fingers are back on the touchpad.
        void CTouchpadScroll::interrupt() {
            if (m_phase == PHASE_COASTING || (m_phase == PHASE_ENDING && m_way != 0))
                end();
        }

        // Leaves the client with the speed to go this way by itself, or with none.
        void CTouchpadScroll::end(double way) {
            if (!m_toolkit.coasts) {
                stop();
                return;
            }
            m_phase      = PHASE_ENDING;
            m_way        = way;
            m_endMs      = nowMs();
            m_lastEvents = LAST_EVENTS;
            nextFrame();
        }

        void CTouchpadScroll::stop() {
            m_phase       = PHASE_IDLE;
            const auto ms = sc<uint32_t>(Time::millis(Time::steadyNow()));
            for (const auto axis : {WL_POINTER_AXIS_VERTICAL_SCROLL, WL_POINTER_AXIS_HORIZONTAL_SCROLL}) {
                if (std::exchange(m_scrolled[axis], false))
                    g_pSeatManager->sendPointerAxis(ms, axis, 0, 0, 0, WL_POINTER_AXIS_SOURCE_FINGER, WL_POINTER_AXIS_RELATIVE_DIRECTION_IDENTICAL);
            }
            g_pSeatManager->sendPointerFrame();
        }

        void CTouchpadScroll::send(const CMacScroll::Distance& distance) {
            const auto ms = sc<uint32_t>(Time::millis(Time::steadyNow()));
            for (const auto axis : {WL_POINTER_AXIS_VERTICAL_SCROLL, WL_POINTER_AXIS_HORIZONTAL_SCROLL}) {
                if (distance[axis] != 0)
                    g_pSeatManager->sendPointerAxis(ms, axis, distance[axis], 0, 0, WL_POINTER_AXIS_SOURCE_FINGER, WL_POINTER_AXIS_RELATIVE_DIRECTION_IDENTICAL);
            }
            g_pSeatManager->sendPointerFrame();
        }

        // One event for every frame of the display keeps the motion even.
        void CTouchpadScroll::nextFrame() {
            if (!m_frame)
                m_frame = Event::bus()->m_events.render.preChecks.listen([this](PHLMONITOR monitor) {
                    if (monitor == m_monitor)
                        tick();
                });
            const auto monitor = State::monitorState()->query().vec(Pointer::mgr()->position()).run();
            m_monitor          = monitor;
            if (monitor)
                monitor->scheduleFrame(Aquamarine::IOutput::AQ_SCHEDULE_ANIMATION);
        }

        // Popups and subsurfaces belong to the client that is being scrolled. All X11 windows share one client.
        bool CTouchpadScroll::focused() const {
            const auto focus    = g_pSeatManager->m_state.pointerFocus.lock();
            const auto scrolled = m_surface.lock();
            return focus && scrolled && (focus == scrolled || (!m_x11 && focus->client() == scrolled->client()));
        }

        bool CTouchpadScroll::sideways() const {
            return m_travel[1] > m_travel[0];
        }

        SToolkit CTouchpadScroll::toolkit(const SP<CWLSurfaceResource>& surface) {
            const auto window = Desktop::viewState()->query().type(Desktop::View::VIEW_TYPE_WINDOW).surface(surface).runWindow();
            m_x11             = window && window->backend().isX11();

            // iced, the toolkit of the Agent, multiplies by the scale of the display.
            if (window && window->metadata().appID() == "com.yuos.Agent" && window->presentation().monitor())
                return {.gain = window->presentation().monitor()->m_scale};

            pid_t pid = 0;
            if (m_x11)
                pid = window->backend().pid();
            else
                wl_client_get_credentials(surface->client(), &pid, nullptr, nullptr);

            std::ifstream     file(std::format("/proc/{}/maps", pid));
            const std::string maps{std::istreambuf_iterator<char>{file}, {}};
            const auto        known  = std::ranges::find_if(TOOLKITS, [&](const auto& toolkit) { return maps.contains(toolkit.first); });
            SToolkit          result = known != TOOLKITS.end() ? known->second : SToolkit{.gain = m_x11 ? X11_GAIN : 1};
            // As an X11 client, Chromium has no inertia of its own.
            if (m_x11 && result.braking != 0)
                result.coasts = false;
            // The Shell turns pages and dismisses notifications when a sideways swipe ends.
            if (Desktop::viewState()->query().type(Desktop::View::VIEW_TYPE_LAYER_SURFACE).surface(surface).runLayer())
                result.coasts = true;
            return result;
        }
    }

    bool touchpadScroll(IPointer::SAxisEvent& event, const SP<IPointer>& device, double speed) {
        static CTouchpadScroll scroll;
        return scroll.onAxis(event, device, speed);
    }
}
