#pragma once

#include "../target/Target.hpp"
#include "../../managers/input/InputManager.hpp"
#include "../../helpers/signal/Signal.hpp"
#include "../../render/Texture.hpp"

#include <optional>
#include <string>
#include <string_view>
#include <vector>

class CMonitorWindowTransactionTest;
class CEventLoopTimer;

namespace Render {
    class CRenderContext;
}

namespace Layout {
    enum eRectCorner : uint8_t;
}

namespace Layout::Supplementary {

    enum eSnapLayout : int8_t {
        SNAP_LAYOUT_NONE              = -1,
        SNAP_LAYOUT_HALF              = 0, // 1:1 Left / Right (2 zones)
        SNAP_LAYOUT_PRIMARY_SECONDARY = 1, // 2:1 Left / Right (2 zones)
        SNAP_LAYOUT_THREE_COLUMNS     = 2, // 1:1:1 Left / Center / Right (3 zones)
        SNAP_LAYOUT_GRID_2X2          = 3, // 2x2 Top-Left / Top-Right / Bottom-Left / Bottom-Right (4 zones)
        SNAP_LAYOUT_COUNT             = 4,
    };

    struct SSnapAssistCard {
        PHLWINDOWREF             window;
        CBox                     box; // logical coords
        std::string              title;
        std::string              appId;
        SP<Render::ITexture>     titleTex;
        Vector2D                 titleSize;
        SP<Render::ITexture>     subTex;
        Vector2D                 subSize;
    };

    // DragStateController contains logic to begin and end a drag, which shouldn't be part of the layout's job. It's stuff like
    // toggling float when dragging tiled, remembering sizes, checking deltas, etc.
    class CDragStateController {
      public:
        CDragStateController() = default;
        ~CDragStateController();

        void           dragBegin(SP<ITarget> target, eMouseBindMode mode, std::optional<Layout::eRectCorner> forcedEdge = std::nullopt, bool exclusiveDeviceGrab = false);
        bool           dragEnd();

        void           mouseMove(const Vector2D& mousePos);
        eMouseBindMode mode() const;
        bool           wasDraggingWindow() const;
        bool           dragThresholdReached() const;
        void           resetDragThresholdReached();
        bool           draggingTiled() const;
        bool           exclusiveDeviceGrab() const;

        bool           snapAssistActive() const;
        void           onSnapAssistHover(const Vector2D& mousePos);
        bool           onSnapAssistClick(const Vector2D& mousePos, uint32_t button);
        void           dismissSnapAssist();
        bool           handleSnapCommand(std::string_view cmd);
        void           drawSnapOverlay(Render::CRenderContext& ctx, PHLMONITOR monitor);

        /*
            Called to try to pick up window for dragging.
            Updates drag related variables and floats window if threshold reached.
            Return true to reject
        */
        bool        updateDragWindow();

        SP<ITarget> target() const;

        struct {
            CSignalT<> motion;
            CSignalT<> ended;
        } m_events;

      private:
        friend class ::CMonitorWindowTransactionTest;

        void                               updateSnapPreview(const Vector2D& mousePos);
        void                               clearSnapPreview();
        void                               armSnapTopHoverTimer();
        void                               disarmSnapTopHoverTimer();
        void                               refreshSnapTheme();
        void                               applySnapAndStartAssist(SP<ITarget> snappedTarget, PHLMONITOR monitor, eSnapLayout layout, int zoneIdx);
        void                               rebuildSnapAssistCards();
        void                               writeSnapStateJson() const;
        static CBox                        workAreaForMonitor(PHLMONITOR monitor);
        static std::vector<CBox>           zonesForLayout(eSnapLayout layout, const CBox& workArea);
        static CBox                        topSnapBarBox(const CBox& workArea);
        static std::vector<CBox>           thumbnailZonesForLayout(eSnapLayout layout, const CBox& barBox);

        WP<ITarget>                        m_target;

        eMouseBindMode                     m_dragMode             = MBIND_INVALID;
        bool                               m_wasDraggingWindow    = false;
        bool                               m_dragThresholdReached = false;
        bool                               m_draggingTiled        = false;
        bool                               m_exclusiveDeviceGrab  = false;

        int                                m_mouseMoveEventCount = 0;
        Vector2D                           m_dragHotspot;
        Vector2D                           m_beginDragXY;
        Vector2D                           m_beginDragUntransformedXY;
        Vector2D                           m_lastDragXY;
        Vector2D                           m_beginDragPositionXY;
        Vector2D                           m_beginDragSizeXY;
        Vector2D                           m_draggingWindowOriginalFloatSize;
        Layout::eRectCorner                m_grabbedCorner = sc<Layout::eRectCorner>(0) /* CORNER_NONE */;
        std::optional<Layout::eRectCorner> m_forcedGrabbedCorner;

        // Snap Layouts & Snap Assist state
        PHLMONITORREF                      m_snapMonitor;
        bool                               m_snapBarVisible       = false;
        bool                               m_snapMenuStandalone   = false;
        bool                               m_snapLightTheme       = true;
        SP<CEventLoopTimer>                m_snapTopHoverTimer;
        PHLWINDOWREF                       m_snapMenuTargetWindow;
        eSnapLayout                        m_activeSnapLayout     = SNAP_LAYOUT_NONE;
        int                                m_activeSnapZone       = -1;

        bool                               m_assistActive         = false;
        eSnapLayout                        m_assistLayout         = SNAP_LAYOUT_NONE;
        std::vector<int>                   m_assistPendingZones;
        std::vector<PHLWINDOWREF>          m_assistSnappedWindows;
        std::vector<SSnapAssistCard>       m_assistCards;
        int                                m_assistHoveredCard    = -1;
        SP<Render::ITexture>               m_assistHeaderTex;
        Vector2D                           m_assistHeaderSize;
    };
};
