// SPDX-License-Identifier: GPL-3.0-only
#pragma once

#include "include/yuos_compositor.h"
#include <cstdint>
#include <functional>
#include <optional>
#include <string>
#include <string_view>

struct wl_client;
struct wl_display;
struct wl_global;

namespace YuOs {
    struct SOrigin {
        uint32_t kind  = 0;
        uint64_t token = 0;
    };

    struct SBackend {
        std::function<void()>         stop;
        std::function<void(uint64_t)> retireContexts;
        // Ownership transfers only when installation succeeds.
        std::function<bool(YuOsSelection*)>                                  installSelection;
        std::function<std::optional<std::string>(const YuOsDesktopRequest&)> desktop;
    };

    bool initialize();
    bool attach(wl_display* display, SBackend backend);
    bool ready(std::string_view display);
    void shutdown();
    void desktopChanged();
    bool globalAllowed(const wl_client* client, const wl_global* global, bool privileged);
    bool permitted(const wl_client* client, uint32_t right);
    bool active();
    // By how the client was started, never by its executable or user configuration.
    bool startedByDesktop(const wl_client* client);
    bool startedByAgent(const wl_client* client);
    bool contextOrigin(wl_client* client, SOrigin& result);
    bool listenerAdded(SOrigin origin);
    void listenerRemoved(SOrigin origin);
    bool acceptsContext(SOrigin origin, int descriptor);

    // Consumes the descriptor. Allocation failure terminates the display.
    wl_client* createClient(int descriptor, SOrigin origin);
}
