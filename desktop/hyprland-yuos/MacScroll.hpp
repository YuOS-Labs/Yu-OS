// SPDX-License-Identifier: BSD-2-Clause
//
// How far a macOS trackpad scrolls and how it coasts once the fingers lift. The algorithm is the
// one of WebKit's ScrollingAccelerationCurve.cpp and MomentumEventDispatcher.cpp, which reproduce
// the scroll filter of macOS.
//
// Copyright (C) 2021 Apple Inc. All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions
// are met:
// 1. Redistributions of source code must retain the above copyright
//    notice, this list of conditions and the following disclaimer.
// 2. Redistributions in binary form must reproduce the above copyright
//    notice, this list of conditions and the following disclaimer in the
//    documentation and/or other materials provided with the distribution.
//
// THIS SOFTWARE IS PROVIDED BY APPLE INC. AND ITS CONTRIBUTORS ``AS IS''
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO,
// THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR
// PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL APPLE INC. OR ITS CONTRIBUTORS
// BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF
// THE POSSIBILITY OF SUCH DAMAGE.
#pragma once

#include <algorithm>
#include <array>
#include <cmath>
#include <deque>
#include <limits>
#include <optional>
#include <utility>

namespace YuOs {
    class CMacScroll {
      public:
        // Vertical, then horizontal, like wl_pointer_axis.
        using Distance = std::array<double, 2>;

        // Finger travel is counted in 1/400 inch, the HIDScrollResolution of Apple's trackpads.
        static constexpr double COUNTS_PER_INCH = 400;
        static constexpr double DEFAULT_SPEED   = 0.3125;
        static constexpr double MAX_SPEED       = 3;

        // HIDTrackpadScrollAcceleration: 0 to 3.
        void setSpeed(double speed) {
            speed           = std::clamp(speed, 0.0, MAX_SPEED);
            const auto high = std::ranges::find_if(CURVES, [&](const auto& curve) { return curve.speed >= speed; });
            if (high == CURVES.begin()) {
                m_curve = *high;
                return;
            }
            const auto   low  = std::prev(high);
            const double part = (speed - low->speed) / (high->speed - low->speed);
            m_curve           = {
                          .speed     = speed,
                          .linear    = std::lerp(low->linear, high->linear, part),
                          .parabolic = std::lerp(low->parabolic, high->parabolic, part),
                          .tangent   = std::lerp(low->tangent, high->tangent, part),
            };
        }

        // The fingers moved. Returns the points to scroll.
        double move(size_t axis, double counts, double ms) {
            if (m_moves.empty() || m_moves.front().ms != ms) {
                m_moves.push_front({.ms = ms, .interval = m_moves.empty() ? std::numeric_limits<double>::infinity() : ms - m_moves.front().ms});
                if (m_moves.size() > MAX_MOVES)
                    m_moves.pop_back();
            }
            m_moves.front().counts[axis] += counts;
            return accelerate(axis, counts, ms);
        }

        // The fingers lifted. It goes on at the speed they had, unless they rested first.
        void lift(double ms) {
            Distance counts{};
            double   time = 0;
            if (!m_moves.empty() && ms - m_moves.front().ms <= LIFT_MS) {
                for (const auto& move : m_moves) {
                    if (move.interval > LIFT_MS || time >= LIFT_MS)
                        break;
                    counts[0] += move.counts[0];
                    counts[1] += move.counts[1];
                    time += move.interval;
                }
                m_startMs = m_moves.front().ms;
            }
            m_step  = time > 0 ? Distance{counts[0] / time * FRAME_MS, counts[1] / time * FRAME_MS} : Distance{};
            m_frame = 0;
            m_from = m_to = m_position = {};
            m_moves.clear();
        }

        // The points to scroll since the last call, or nothing once it has come to rest.
        std::optional<Distance> coast(double ms) {
            const double frame = (ms - m_startMs) / FRAME_MS;
            while (m_frame < frame && coasting())
                step();
            if (!coasting() && m_position == m_to)
                return std::nullopt;

            const double   part = std::clamp(frame - (m_frame - 1), 0.0, 1.0);
            const Distance next = part < 1 ? Distance{std::lerp(m_from[0], m_to[0], part), std::lerp(m_from[1], m_to[1], part)} : m_to;
            const auto     last = std::exchange(m_position, next);
            return Distance{next[0] - last[0], next[1] - last[1]};
        }

      private:
        struct SCurve {
            double speed = 0, linear = 0, parabolic = 0, tangent = 0;

            double points(double velocity) const {
                const double q       = velocity / (COUNTS_PER_INCH / RATE);
                const auto   polynom = [this](double x) { return linear * x + std::pow(parabolic * x, 2); };
                double       result  = polynom(std::min(q, tangent));
                if (q > tangent) {
                    const double slope = linear + 2 * tangent * std::pow(parabolic, 2);
                    result += slope * (std::min(q, ROOT) - tangent);
                    if (q > ROOT)
                        result = std::sqrt(result * result + 2 * result * slope * (q - ROOT));
                }
                return result * 96 / RATE;
            }
        };

        struct SEvent {
            double counts = 0, interval = 0;
        };

        struct SMove {
            double   ms = 0, interval = 0;
            Distance counts{};
        };

        static constexpr double RATE      = 67;
        static constexpr double FRAME_MS  = 1000.0 / 60;
        static constexpr double LIFT_MS   = 50;
        static constexpr size_t MAX_MOVES = 32;
        static constexpr double ROOT      = 12;

        // HIDScrollAccelCurves of the trackpads built into MacBook Pros, one for each step of the speed setting.
        static constexpr std::array<SCurve, 10> CURVES = {{
            {0, 1, 0, 6},
            {0.125, 0.95, 0.6, 6.2},
            {0.5, 0.9, 0.9, 6.4},
            {0.6875, 0.85, 1.2, 6.6},
            {0.875, 0.8, 1.4, 6.8},
            {1, 0.75, 1.6, 7},
            {1.5, 0.7, 1.8, 7.2},
            {2, 0.65, 2, 7.4},
            {2.5, 0.6, 2.2, 7.6},
            {3, 0.55, 2.4, 7.8},
        }};

        double accelerate(size_t axis, double counts, double ms) {
            if (counts == 0)
                return 0;

            auto&        events   = m_events[axis];
            const double interval = std::max(0.0, ms - std::exchange(m_eventMs[axis], ms));
            if (interval > 500 || (!events.empty() && (events.front().counts > 0) != (counts > 0)))
                events.clear();
            events.push_front({counts, interval});
            if (events.size() > 9)
                events.pop_back();

            double distance = 0, time = 0, count = 0;
            for (const auto& event : events) {
                distance += std::abs(event.counts);
                time += std::min(event.interval, 150.0);
                ++count;
                if (event.interval > 150 || time >= 500)
                    break;
            }
            const double average  = std::clamp(time / count, 1.0, 150.0);
            const double velocity = std::max((2 * average * average - 955 * average + 98369) / 65536 * distance / count, 1.0 / 65536);
            return counts * m_curve.points(velocity) / velocity;
        }

        bool coasting() const {
            return std::abs(m_step[0]) > 0.5 || std::abs(m_step[1]) > 0.5;
        }

        void step() {
            const double velocity = std::hypot(m_step[0], m_step[1]) / FRAME_MS * 1000;
            const double weak     = std::max(0.0, (250 - velocity) / 250);
            const double decay    = std::pow(0.975 - (0.975 - 0.91) * weak, FRAME_MS / 8);
            m_from                = m_to;
            ++m_frame;
            for (size_t axis = 0; axis < 2; ++axis) {
                m_step[axis] *= decay;
                m_to[axis] += accelerate(axis, m_step[axis], m_startMs + m_frame * FRAME_MS);
            }
        }

        SCurve                            m_curve = CURVES[0];
        std::array<std::deque<SEvent>, 2> m_events;
        std::array<double, 2>             m_eventMs = {-std::numeric_limits<double>::infinity(), -std::numeric_limits<double>::infinity()};
        std::deque<SMove>                 m_moves;

        // Coasting: counts per 1/60 second, and the points covered before and after the current one.
        Distance m_step{}, m_from{}, m_to{}, m_position{};
        double   m_startMs = 0;
        int      m_frame   = 0;
    };
}
