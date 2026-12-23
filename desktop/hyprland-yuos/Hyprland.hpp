// SPDX-License-Identifier: GPL-3.0-only
#pragma once

#include "include/yuos_compositor.h"
#include "../hyprland/src/desktop/DesktopTypes.hpp"
#include <optional>
#include <string>

namespace YuOs {
    bool                       installSelection(YuOsSelection* selection);
    void                       clearSelection();
    std::optional<std::string> desktop(const YuOsDesktopRequest& request);
    bool                       hiddenFromAgent(const PHLWINDOW& window);
    bool                       hiddenFromAgent(const PHLLS& layer);
}
