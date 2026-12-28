// SPDX-License-Identifier: GPL-3.0-only
#pragma once

#include "include/yuos_compositor.h"
#include "../hyprland/src/desktop/DesktopTypes.hpp"
#include "../hyprland/src/devices/IPointer.hpp"
#include <optional>
#include <string>

namespace YuOs {
    bool                       installSelection(YuOsSelection* selection);
    void                       clearSelection();
    std::optional<std::string> desktop(const YuOsDesktopRequest& request);
    bool                       agentUi(const PHLWINDOW& window);
    bool                       agentUi(const PHLLS& layer);
    bool                       hiddenFromAgent(const PHLWINDOW& window);
    bool                       hiddenFromAgent(const PHLLS& layer);
    bool                       touchpadScroll(IPointer::SAxisEvent& event, const SP<IPointer>& device, double speed);
}
