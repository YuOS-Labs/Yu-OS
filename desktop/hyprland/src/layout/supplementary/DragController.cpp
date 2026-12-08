#include "DragController.hpp"
#include "../../desktop/view/window/WindowEffectsController.hpp"
#include "../../desktop/view/window/WindowGroupMembership.hpp"
#include "../../desktop/view/window/WindowMetadata.hpp"
#include "../../desktop/view/window/WindowPresentation.hpp"

#include "../LayoutManager.hpp"
#include "../space/Space.hpp"
#include "../target/WindowTarget.hpp"

#include "../../Compositor.hpp"
#include "../../managers/SeatManager.hpp"
#include "../../managers/eventLoop/EventLoopManager.hpp"
#include "../../managers/eventLoop/EventLoopTimer.hpp"
#include "../../pointer/PointerManager.hpp"
#include "../../pointer/cursor/CursorShapeOverrideController.hpp"
#include "../../managers/fullscreen/FullscreenController.hpp"
#include "../../desktop/state/FocusState.hpp"
#include "../../desktop/state/WindowState.hpp"
#include "../../desktop/history/WindowHistoryTracker.hpp"
#include "../../desktop/view/Group.hpp"
#include "../../render/Framebuffer.hpp"
#include "../../render/Renderer.hpp"
#include "../../render/pass/BorderPassElement.hpp"
#include "../../render/pass/RectPassElement.hpp"
#include "../../render/pass/TexPassElement.hpp"
#include "../../state/MonitorState.hpp"

#include <hyprutils/utils/ScopeGuard.hpp>
#include <algorithm>
#include <cctype>
#include <cstdlib>
#include <filesystem>
#include <format>
#include <fstream>
#include <iterator>
#include <numbers>
#include <string_view>

using namespace Layout;
using namespace Layout::Supplementary;

static bool isResizeMode(eMouseBindMode mode) {
    return mode == MBIND_RESIZE || mode == MBIND_RESIZE_FORCE_RATIO || mode == MBIND_RESIZE_BLOCK_RATIO;
}

static std::string_view cursorForResizeEdge(eRectCorner edge) {
    if (edgeTop(edge) && edgeLeft(edge))
        return "nw-resize";
    if (edgeTop(edge) && edgeRight(edge))
        return "ne-resize";
    if (edgeBottom(edge) && edgeRight(edge))
        return "se-resize";
    if (edgeBottom(edge) && edgeLeft(edge))
        return "sw-resize";
    if (edgeTop(edge))
        return "n-resize";
    if (edgeBottom(edge))
        return "s-resize";
    if (edgeLeft(edge))
        return "w-resize";
    if (edgeRight(edge))
        return "e-resize";

    return "se-resize";
}

static void setClientResizingState(SP<ITarget> target, bool resizing) {
    if (!target || !target->window())
        return;

    target->window()->backend().setResizing(resizing);
}

CDragStateController::~CDragStateController() {
    if (m_snapTopHoverTimer) {
        m_snapTopHoverTimer->cancel();
        if (g_pEventLoopManager)
            g_pEventLoopManager->removeTimer(m_snapTopHoverTimer);
        m_snapTopHoverTimer.reset();
    }
}

SP<ITarget> CDragStateController::target() const {
    return m_target.lock();
}

eMouseBindMode CDragStateController::mode() const {
    return m_dragMode;
}

bool CDragStateController::wasDraggingWindow() const {
    return m_wasDraggingWindow;
}

bool CDragStateController::dragThresholdReached() const {
    return m_dragThresholdReached;
}

void CDragStateController::resetDragThresholdReached() {
    m_dragThresholdReached = false;
}

bool CDragStateController::draggingTiled() const {
    return m_draggingTiled;
}

bool CDragStateController::exclusiveDeviceGrab() const {
    return m_exclusiveDeviceGrab && !m_target.expired();
}

bool CDragStateController::updateDragWindow() {
    const auto  DRAGGINGTARGET = m_target.lock();
    const bool  WAS_FULLSCREEN = DRAGGINGTARGET->window() ? Fullscreen::controller()->isFullscreen(DRAGGINGTARGET->window()) : false;
    static auto PDRAGCENTER    = CConfigValue<Config::BOOL>("binds:drag_center_window");

    // geometry before we un-fullscreen / untile, needed to map the grab point onto the new window
    const CBox PRE_DRAG_BOX = DRAGGINGTARGET->position();

    // places the window under the cursor after its geometry changed. Without drag_center_window, the
    // grab point keeps its relative position: grabbing 80% across the fullscreen surface leaves the
    // cursor 80% across the restored window
    const auto MAPDRAGHOTSPOT = [this](const SP<ITarget>& target, const CBox& oldBox) {
        const auto MOUSECOORDS = g_pInputManager->getMouseCoordsInternal();
        const auto NEWSIZE     = target->position().size();
        const auto OLDSIZE     = oldBox.size();

        if (*PDRAGCENTER)
            m_dragHotspot = NEWSIZE / 2.F;
        else {
            const Vector2D REL = {OLDSIZE.x > 0 ? (MOUSECOORDS.x - oldBox.pos().x) / OLDSIZE.x : 0.5, OLDSIZE.y > 0 ? (MOUSECOORDS.y - oldBox.pos().y) / OLDSIZE.y : 0.5};

            m_dragHotspot = REL.clamp(Vector2D{0.F, 0.F}, Vector2D{1.F, 1.F}) * NEWSIZE;
        }

        target->setPositionGlobal(CBox{MOUSECOORDS - m_dragHotspot, NEWSIZE});
    };

    if (m_dragThresholdReached) {
        if (WAS_FULLSCREEN) {
            LOG(Log::DEBUG, "Dragging a fullscreen window");
            Fullscreen::controller()->setFullscreenMode(DRAGGINGTARGET->window(), Fullscreen::FSMODE_NONE);
        }

        const auto PWORKSPACE     = DRAGGINGTARGET->workspace();
        const auto DRAGGINGWINDOW = DRAGGINGTARGET->window();

        if (Fullscreen::controller()->hasFullscreen(PWORKSPACE) && (!DRAGGINGTARGET->floating() || !DRAGGINGWINDOW->isAllowedOverFullscreen())) {
            LOG(Log::DEBUG, "Rejecting drag on a fullscreen workspace. (window under fullscreen)");
            dragEnd();
            return true;
        }
    }

    m_draggingTiled                   = false;
    m_draggingWindowOriginalFloatSize = DRAGGINGTARGET->lastFloatingSize();

    if (WAS_FULLSCREEN && DRAGGINGTARGET->floating() && m_dragThresholdReached) {
        MAPDRAGHOTSPOT(DRAGGINGTARGET, PRE_DRAG_BOX);
    } else if (!DRAGGINGTARGET->floating() && m_dragMode == MBIND_MOVE) {
        Vector2D MINSIZE = DRAGGINGTARGET->minSize().value_or(Vector2D{MIN_WINDOW_SIZE, MIN_WINDOW_SIZE});
        DRAGGINGTARGET->rememberFloatingSize((DRAGGINGTARGET->position().size() * 0.8489).clamp(MINSIZE, Vector2D{}).floor());

        if (m_dragThresholdReached) {
            g_layoutManager->changeFloatingMode(DRAGGINGTARGET);
            m_draggingTiled = true;

            MAPDRAGHOTSPOT(DRAGGINGTARGET, PRE_DRAG_BOX);
        }
    }

    const auto DRAG_ORIGINAL_BOX = DRAGGINGTARGET->position();

    m_beginDragXY              = g_pInputManager->getMouseCoordsInternal();
    m_beginDragUntransformedXY = Pointer::mgr()->untransformedPosition();
    m_beginDragPositionXY      = DRAG_ORIGINAL_BOX.pos();
    m_beginDragSizeXY          = DRAG_ORIGINAL_BOX.size();
    m_lastDragXY               = m_beginDragXY;
    m_dragHotspot              = m_beginDragXY - m_beginDragPositionXY;

    return false;
}

void CDragStateController::dragBegin(SP<ITarget> target, eMouseBindMode mode, std::optional<eRectCorner> forcedEdge, bool exclusiveDeviceGrab) {
    dismissSnapAssist();
    clearSnapPreview();
    refreshSnapTheme();
    m_target              = target;
    m_dragMode            = mode;
    m_draggingTiled       = false;
    m_forcedGrabbedCorner = forcedEdge;
    m_exclusiveDeviceGrab = exclusiveDeviceGrab;
    m_grabbedCorner       = CORNER_NONE;

    const auto  DRAGGINGTARGET = m_target.lock();
    static auto PDRAGTHRESHOLD = CConfigValue<Config::INTEGER>("binds:drag_threshold");

    m_mouseMoveEventCount = 1;
    m_beginDragSizeXY     = Vector2D();

    // Window will be floating. Let's check if it's valid. It should be, but I don't like crashing.
    if (!validMapped(DRAGGINGTARGET->window())) {
        LOG(Log::ERR, "Dragging attempted on an invalid window (not mapped)");
        dragEnd();
        return;
    }

    if (!DRAGGINGTARGET->workspace()) {
        LOG(Log::ERR, "Dragging attempted on an invalid window (no workspace)");
        dragEnd();
        return;
    }

    // Try to pick up dragged window now if drag_threshold is disabled
    // or at least update dragging related variables for the cursors
    m_dragThresholdReached = *PDRAGTHRESHOLD <= 0;
    if (updateDragWindow())
        return;

    // get the grab corner
    static auto RESIZECORNER = CConfigValue<Config::INTEGER>("general:resize_corner");
    if (m_forcedGrabbedCorner && *m_forcedGrabbedCorner != CORNER_NONE) {
        m_grabbedCorner = *m_forcedGrabbedCorner;
        Pointer::Cursor::overrideController->setOverride(std::string{cursorForResizeEdge(m_grabbedCorner)}, Pointer::Cursor::CURSOR_OVERRIDE_SPECIAL_ACTION);
    } else if (*RESIZECORNER != 0 && *RESIZECORNER <= 4 && DRAGGINGTARGET->floating()) {
        switch (*RESIZECORNER) {
            case 1:
                m_grabbedCorner = CORNER_TOPLEFT;
                Pointer::Cursor::overrideController->setOverride("nw-resize", Pointer::Cursor::CURSOR_OVERRIDE_SPECIAL_ACTION);
                break;
            case 2:
                m_grabbedCorner = CORNER_TOPRIGHT;
                Pointer::Cursor::overrideController->setOverride("ne-resize", Pointer::Cursor::CURSOR_OVERRIDE_SPECIAL_ACTION);
                break;
            case 3:
                m_grabbedCorner = CORNER_BOTTOMRIGHT;
                Pointer::Cursor::overrideController->setOverride("se-resize", Pointer::Cursor::CURSOR_OVERRIDE_SPECIAL_ACTION);
                break;
            case 4:
                m_grabbedCorner = CORNER_BOTTOMLEFT;
                Pointer::Cursor::overrideController->setOverride("sw-resize", Pointer::Cursor::CURSOR_OVERRIDE_SPECIAL_ACTION);
                break;
        }
    } else if (m_beginDragXY.x < m_beginDragPositionXY.x + m_beginDragSizeXY.x / 2.F) {
        if (m_beginDragXY.y < m_beginDragPositionXY.y + m_beginDragSizeXY.y / 2.F) {
            m_grabbedCorner = CORNER_TOPLEFT;
            Pointer::Cursor::overrideController->setOverride("nw-resize", Pointer::Cursor::CURSOR_OVERRIDE_SPECIAL_ACTION);
        } else {
            m_grabbedCorner = CORNER_BOTTOMLEFT;
            Pointer::Cursor::overrideController->setOverride("sw-resize", Pointer::Cursor::CURSOR_OVERRIDE_SPECIAL_ACTION);
        }
    } else {
        if (m_beginDragXY.y < m_beginDragPositionXY.y + m_beginDragSizeXY.y / 2.F) {
            m_grabbedCorner = CORNER_TOPRIGHT;
            Pointer::Cursor::overrideController->setOverride("ne-resize", Pointer::Cursor::CURSOR_OVERRIDE_SPECIAL_ACTION);
        } else {
            m_grabbedCorner = CORNER_BOTTOMRIGHT;
            Pointer::Cursor::overrideController->setOverride("se-resize", Pointer::Cursor::CURSOR_OVERRIDE_SPECIAL_ACTION);
        }
    }

    if (!isResizeMode(m_dragMode))
        Pointer::Cursor::overrideController->setOverride("grabbing", Pointer::Cursor::CURSOR_OVERRIDE_SPECIAL_ACTION);

    if (m_exclusiveDeviceGrab)
        g_pSeatManager->setPointerFocus(nullptr, {});

    DRAGGINGTARGET->damageEntire();

    Keybinds::mgr()->shadowBinds();

    if (DRAGGINGTARGET->window()) {
        Desktop::focusState()->rawWindowFocus(DRAGGINGTARGET->window(), Desktop::FOCUS_REASON_DESKTOP_STATE_CHANGE);
        Desktop::windowState()->raise(DRAGGINGTARGET->window());
    }

    if (isResizeMode(m_dragMode))
        setClientResizingState(DRAGGINGTARGET, true);
}
bool CDragStateController::dragEnd() {
    auto draggingTarget = m_target.lock();

    if (!draggingTarget)
        return false;

    // Consume the last motion's deferred warp before drop handling can replace its geometry.
    if (const auto WINDOW = draggingTarget->window(); validMapped(WINDOW)) {
        if (const auto GROUP = WINDOW->grouping().group()) {
            const auto WINDOWS = GROUP->windows();
            for (const auto& member : WINDOWS) {
                if (const auto W = member.lock(); validMapped(W))
                    W->flushPendingGeometry();

                if (m_target.lock() != draggingTarget)
                    return true;
            }
        } else
            WINDOW->flushPendingGeometry();
    }

    if (m_target.lock() != draggingTarget)
        return true;

    Hyprutils::Utils::CScopeGuard notifyEnded([this] { m_events.ended.emit(); });

    m_mouseMoveEventCount = 1;

    if (!validMapped(draggingTarget->window())) {
        if (draggingTarget->window()) {
            Pointer::Cursor::overrideController->unsetOverride(Pointer::Cursor::CURSOR_OVERRIDE_SPECIAL_ACTION);
            m_target.reset();
        }
        m_dragMode            = MBIND_INVALID;
        m_exclusiveDeviceGrab = false;
        m_forcedGrabbedCorner.reset();
        return true;
    }

    Pointer::Cursor::overrideController->unsetOverride(Pointer::Cursor::CURSOR_OVERRIDE_SPECIAL_ACTION);
    m_target.reset();
    m_wasDraggingWindow = true;

    const auto snappedMonitor = m_snapMonitor.lock();
    const auto snappedLayout  = m_activeSnapLayout;
    const int  snappedZone    = m_activeSnapZone;
    const bool hasSnapTarget  = (m_dragMode == MBIND_MOVE && snappedMonitor && snappedLayout != SNAP_LAYOUT_NONE && snappedZone >= 0);
    clearSnapPreview();

    if (hasSnapTarget && draggingTarget->window()) {
        if (const auto W = draggingTarget->window(); W) {
            W->effects().resetMotionBlur();
            W->presentation().clearFloatingOffset();
        }
        m_wasDraggingWindow   = false;
        m_dragMode            = MBIND_INVALID;
        m_exclusiveDeviceGrab = false;
        m_draggingTiled       = false;
        m_forcedGrabbedCorner.reset();
        applySnapAndStartAssist(draggingTarget, snappedMonitor, snappedLayout, snappedZone);
        return true;
    }

    if (m_dragMode == MBIND_MOVE && draggingTarget->window()) {
        draggingTarget->damageEntire();

        const auto DRAGGING_WINDOW = draggingTarget->window();

        const auto MOUSECOORDS = g_pInputManager->getMouseCoordsInternal();
        PHLWINDOW  pWindow =
            Desktop::viewState()->hitTest().windowAt(MOUSECOORDS, Desktop::View::RESERVED_EXTENTS | Desktop::View::INPUT_EXTENTS | Desktop::View::ALLOW_FLOATING, DRAGGING_WINDOW);

        if (pWindow) {
            if (pWindow->presentation().checkInputOnDecorations(INPUT_TYPE_DRAG_END, MOUSECOORDS, DRAGGING_WINDOW)) {
                m_wasDraggingWindow   = false;
                m_dragMode            = MBIND_INVALID;
                m_exclusiveDeviceGrab = false;
                m_forcedGrabbedCorner.reset();
                return true;
            }

            const bool  FLOATEDINTOTILED = !pWindow->isFloating() && !m_draggingTiled;
            static auto PDRAGINTOGROUP   = CConfigValue<Config::INTEGER>("group:drag_into_group");

            if (pWindow->grouping().group() && DRAGGING_WINDOW->grouping().canBeGroupedInto(pWindow->grouping().group()) && *PDRAGINTOGROUP == 1 && !FLOATEDINTOTILED) {
                pWindow->grouping().group()->add(DRAGGING_WINDOW);
                // fix the draggingTarget, now it's DRAGGING_WINDOW
                draggingTarget = DRAGGING_WINDOW->windowTarget();
            }
        }
    }

    if (const auto W = draggingTarget->window(); W) {
        W->effects().resetMotionBlur();
        W->presentation().clearFloatingOffset();
    }

    if (m_draggingTiled) {
        // make sure to check if we are floating because drag into group could make us tiled already
        if (draggingTarget->floating())
            g_layoutManager->changeFloatingMode(draggingTarget);

        draggingTarget->rememberFloatingSize(m_draggingWindowOriginalFloatSize);
    }

    draggingTarget->damageEntire();

    g_layoutManager->setTargetGeom(draggingTarget->position(), draggingTarget);

    Desktop::focusState()->fullWindowFocus(draggingTarget->window(), Desktop::FOCUS_REASON_DESKTOP_STATE_CHANGE);

    m_wasDraggingWindow = false;
    if (isResizeMode(m_dragMode))
        setClientResizingState(draggingTarget, false);

    m_dragMode            = MBIND_INVALID;
    m_exclusiveDeviceGrab = false;
    m_draggingTiled       = false;
    m_forcedGrabbedCorner.reset();
    return true;
}

void CDragStateController::mouseMove(const Vector2D& mousePos) {
    if (m_target.expired())
        return;

    const auto  DRAGGINGTARGET = m_target.lock();
    static auto PDRAGTHRESHOLD = CConfigValue<Config::INTEGER>("binds:drag_threshold");

    // Window invalid or drag begin size 0,0 meaning we rejected it.
    if ((!validMapped(DRAGGINGTARGET->window()) || m_beginDragSizeXY == Vector2D())) {
        dragEnd();
        return;
    }

    // Yoink dragged window here instead if using drag_threshold and it has been reached
    if (*PDRAGTHRESHOLD > 0 && !m_dragThresholdReached) {
        if ((m_beginDragUntransformedXY.distanceSq(Pointer::mgr()->untransformedPosition()) <= std::pow(*PDRAGTHRESHOLD, 2) && m_beginDragXY == m_lastDragXY))
            return;
        m_dragThresholdReached = true;
        if (updateDragWindow())
            return;
        m_events.motion.emit();
    }

    static auto TIMER = std::chrono::steady_clock::now(), MSTIMER = TIMER;

    const auto  DELTA     = Vector2D(mousePos.x - m_beginDragXY.x, mousePos.y - m_beginDragXY.y);
    const auto  TICKDELTA = Vector2D(mousePos.x - m_lastDragXY.x, mousePos.y - m_lastDragXY.y);

    static auto SNAPENABLED = CConfigValue<Config::INTEGER>("general:snap:enabled");

    const auto  TIMERDELTA    = std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now() - TIMER).count();
    const auto  MSDELTA       = std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now() - MSTIMER).count();
    const auto  MSMONITOR     = 1000.0 / (g_pHyprRenderer->m_mostHzMonitor ? g_pHyprRenderer->m_mostHzMonitor->m_refreshRate : 60.0);
    static int  totalMs       = 0;
    bool        canSkipUpdate = true;

    MSTIMER = std::chrono::steady_clock::now();

    if (m_mouseMoveEventCount == 1)
        totalMs = 0;

    if (MSMONITOR > 16.0) {
        totalMs += MSDELTA < MSMONITOR ? MSDELTA : std::round(totalMs * 1.0 / m_mouseMoveEventCount);
        m_mouseMoveEventCount += 1;

        // check if time-window is enough to skip update on 60hz monitor
        canSkipUpdate = std::clamp(MSMONITOR - TIMERDELTA, 0.0, MSMONITOR) > totalMs * 1.0 / m_mouseMoveEventCount;
    }

    if ((abs(TICKDELTA.x) < 1.f && abs(TICKDELTA.y) < 1.f) || (TIMERDELTA < MSMONITOR && canSkipUpdate && (m_dragMode != MBIND_MOVE)))
        return;

    TIMER = std::chrono::steady_clock::now();

    m_lastDragXY = mousePos;

    DRAGGINGTARGET->damageEntire();

    const auto MOTIONWINDOW = DRAGGINGTARGET->window();
    const bool TRACKMOTION  = validMapped(MOTIONWINDOW);
    CBox       previousFull;

    if (TRACKMOTION)
        previousFull = MOTIONWINDOW->getFullWindowBoundingBox();

    if (m_dragMode == MBIND_MOVE) {

        Vector2D newPos  = mousePos - m_dragHotspot;
        Vector2D newSize = DRAGGINGTARGET->position().size();

        if (*SNAPENABLED && !m_draggingTiled)
            g_layoutManager->performSnap(newPos, newSize, DRAGGINGTARGET, MBIND_MOVE, -1, m_beginDragSizeXY);

        newPos = newPos.round();

        DRAGGINGTARGET->setPositionGlobal({newPos, newSize});
        DRAGGINGTARGET->warpPositionSize();
        updateSnapPreview(mousePos);
    } else if (isResizeMode(m_dragMode)) {
        if (DRAGGINGTARGET->floating()) {

            Vector2D MINSIZE = DRAGGINGTARGET->minSize().value_or(Vector2D{MIN_WINDOW_SIZE, MIN_WINDOW_SIZE});
            Vector2D MAXSIZE = DRAGGINGTARGET->maxSize().value_or(Math::VECTOR2D_MAX);

            Vector2D newSize = m_beginDragSizeXY;
            Vector2D newPos  = m_beginDragPositionXY;

            if (edgeRight(m_grabbedCorner))
                newSize.x += DELTA.x;
            else if (edgeLeft(m_grabbedCorner))
                newSize.x -= DELTA.x;

            if (edgeBottom(m_grabbedCorner))
                newSize.y += DELTA.y;
            else if (edgeTop(m_grabbedCorner))
                newSize.y -= DELTA.y;

            eMouseBindMode mode = m_dragMode;
            if (DRAGGINGTARGET->window() && DRAGGINGTARGET->window()->m_ruleApplicator->keepAspectRatio().valueOrDefault() && mode != MBIND_RESIZE_BLOCK_RATIO)
                mode = MBIND_RESIZE_FORCE_RATIO;

            if (m_beginDragSizeXY.x >= 1 && m_beginDragSizeXY.y >= 1 && mode == MBIND_RESIZE_FORCE_RATIO) {

                const float RATIO = m_beginDragSizeXY.y / m_beginDragSizeXY.x;

                if (MINSIZE.x * RATIO > MINSIZE.y)
                    MINSIZE = Vector2D(MINSIZE.x, MINSIZE.x * RATIO);
                else
                    MINSIZE = Vector2D(MINSIZE.y / RATIO, MINSIZE.y);

                if (MAXSIZE.x * RATIO < MAXSIZE.y)
                    MAXSIZE = Vector2D(MAXSIZE.x, MAXSIZE.x * RATIO);
                else
                    MAXSIZE = Vector2D(MAXSIZE.y / RATIO, MAXSIZE.y);

                if (newSize.x * RATIO > newSize.y)
                    newSize = Vector2D(newSize.x, newSize.x * RATIO);
                else
                    newSize = Vector2D(newSize.y / RATIO, newSize.y);
            }

            newSize = newSize.clamp(MINSIZE, MAXSIZE);

            if (edgeLeft(m_grabbedCorner))
                newPos.x += (m_beginDragSizeXY - newSize).x;
            if (edgeTop(m_grabbedCorner))
                newPos.y += (m_beginDragSizeXY - newSize).y;

            if (*SNAPENABLED) {
                g_layoutManager->performSnap(newPos, newSize, DRAGGINGTARGET, mode, m_grabbedCorner, m_beginDragSizeXY);
                newSize = newSize.clamp(MINSIZE, MAXSIZE);
            }

            CBox wb = {newPos, newSize};
            wb.round();

            DRAGGINGTARGET->setPositionGlobal(wb);
            DRAGGINGTARGET->warpPositionSize();
        } else {
            g_layoutManager->resizeTarget(TICKDELTA, DRAGGINGTARGET, m_grabbedCorner);
            DRAGGINGTARGET->warpPositionSize();
        }
    }

    if (TRACKMOTION)
        MOTIONWINDOW->effects().onPositionUpdate(previousFull, MOTIONWINDOW->getFullWindowBoundingBox(), Desktop::View::WINDOW_UPDATE_MOUSE);

    // get middle point
    Vector2D middle = DRAGGINGTARGET->position().middle();

    // and check its monitor
    const auto PMONITOR = State::monitorState()->query().vec(middle).run();

    if (PMONITOR && PMONITOR->m_activeWorkspace && DRAGGINGTARGET->floating() /* If we're resizing a tiled target, don't do this */) {
        const auto WS = PMONITOR->m_activeSpecialWorkspace ? PMONITOR->m_activeSpecialWorkspace : PMONITOR->m_activeWorkspace;
        DRAGGINGTARGET->assignToSpace(WS->space());
    }

    DRAGGINGTARGET->damageEntire();
    m_events.motion.emit();
}

CBox CDragStateController::workAreaForMonitor(PHLMONITOR monitor) {
    if (!monitor)
        return {};
    return monitor->logicalBoxMinusReserved();
}

std::vector<CBox> CDragStateController::zonesForLayout(eSnapLayout layout, const CBox& workArea) {
    constexpr double PAD = 8.0;
    constexpr double GAP = 8.0;
    const double     x   = workArea.x + PAD;
    const double     y   = workArea.y + PAD;
    const double     w   = std::max(64.0, workArea.w - PAD * 2.0);
    const double     h   = std::max(64.0, workArea.h - PAD * 2.0);

    switch (layout) {
        case SNAP_LAYOUT_HALF: {
            const double halfW = std::floor((w - GAP) / 2.0);
            return {
                CBox{x, y, halfW, h}.round(),
                CBox{x + halfW + GAP, y, w - halfW - GAP, h}.round(),
            };
        }
        case SNAP_LAYOUT_PRIMARY_SECONDARY: {
            const double leftW  = std::floor((w - GAP) * 0.65);
            const double rightW = w - leftW - GAP;
            return {
                CBox{x, y, leftW, h}.round(),
                CBox{x + leftW + GAP, y, rightW, h}.round(),
            };
        }
        case SNAP_LAYOUT_THREE_COLUMNS: {
            const double colW  = std::floor((w - GAP * 2.0) / 3.0);
            const double lastW = w - (colW + GAP) * 2.0;
            return {
                CBox{x, y, colW, h}.round(),
                CBox{x + colW + GAP, y, colW, h}.round(),
                CBox{x + (colW + GAP) * 2.0, y, lastW, h}.round(),
            };
        }
        case SNAP_LAYOUT_GRID_2X2: {
            const double halfW = std::floor((w - GAP) / 2.0);
            const double remW  = w - halfW - GAP;
            const double halfH = std::floor((h - GAP) / 2.0);
            const double remH  = h - halfH - GAP;
            return {
                CBox{x, y, halfW, halfH}.round(),
                CBox{x + halfW + GAP, y, remW, halfH}.round(),
                CBox{x, y + halfH + GAP, halfW, remH}.round(),
                CBox{x + halfW + GAP, y + halfH + GAP, remW, remH}.round(),
            };
        }
        default: return {};
    }
}

CBox CDragStateController::topSnapBarBox(const CBox& workArea) {
    constexpr double BAR_W = 436.0;
    constexpr double BAR_H = 68.0;
    const double     x     = workArea.x + (workArea.w - BAR_W) / 2.0;
    const double     y     = workArea.y + 10.0;
    return CBox{x, y, BAR_W, BAR_H}.round();
}

std::vector<CBox> CDragStateController::thumbnailZonesForLayout(eSnapLayout layout, const CBox& barBox) {
    constexpr double PAD_X   = 14.0;
    constexpr double PAD_Y   = 10.0;
    constexpr double THUMB_W = 90.0;
    constexpr double THUMB_H = 48.0;
    constexpr double GAP_X   = 16.0;
    constexpr double INNER   = 3.0;

    const int        idx = sc<int>(layout);
    if (idx < 0 || idx >= SNAP_LAYOUT_COUNT)
        return {};

    const double tx = barBox.x + PAD_X + idx * (THUMB_W + GAP_X);
    const double ty = barBox.y + PAD_Y;

    switch (layout) {
        case SNAP_LAYOUT_HALF: {
            const double hw = std::floor((THUMB_W - INNER) / 2.0);
            return {
                CBox{tx, ty, hw, THUMB_H}.round(),
                CBox{tx + hw + INNER, ty, THUMB_W - hw - INNER, THUMB_H}.round(),
            };
        }
        case SNAP_LAYOUT_PRIMARY_SECONDARY: {
            const double lw = std::floor((THUMB_W - INNER) * 0.65);
            return {
                CBox{tx, ty, lw, THUMB_H}.round(),
                CBox{tx + lw + INNER, ty, THUMB_W - lw - INNER, THUMB_H}.round(),
            };
        }
        case SNAP_LAYOUT_THREE_COLUMNS: {
            const double cw = std::floor((THUMB_W - INNER * 2.0) / 3.0);
            return {
                CBox{tx, ty, cw, THUMB_H}.round(),
                CBox{tx + cw + INNER, ty, cw, THUMB_H}.round(),
                CBox{tx + (cw + INNER) * 2.0, ty, THUMB_W - (cw + INNER) * 2.0, THUMB_H}.round(),
            };
        }
        case SNAP_LAYOUT_GRID_2X2: {
            const double hw = std::floor((THUMB_W - INNER) / 2.0);
            const double hh = std::floor((THUMB_H - INNER) / 2.0);
            return {
                CBox{tx, ty, hw, hh}.round(),
                CBox{tx + hw + INNER, ty, THUMB_W - hw - INNER, hh}.round(),
                CBox{tx, ty + hh + INNER, hw, THUMB_H - hh - INNER}.round(),
                CBox{tx + hw + INNER, ty + hh + INNER, THUMB_W - hw - INNER, THUMB_H - hh - INNER}.round(),
            };
        }
        default: return {};
    }
}

void CDragStateController::armSnapTopHoverTimer() {
    if (!g_pEventLoopManager)
        return;

    constexpr auto TOP_DWELL_DELAY = std::chrono::milliseconds(1000);
    if (!m_snapTopHoverTimer) {
        m_snapTopHoverTimer = makeShared<CEventLoopTimer>(
            TOP_DWELL_DELAY,
            [this](SP<CEventLoopTimer>, void*) {
                if (m_dragMode != MBIND_MOVE || m_target.expired() || m_snapBarVisible)
                    return;
                const auto mousePos = g_pInputManager->getMouseCoordsInternal();
                const auto PMONITOR = State::monitorState()->query().vec(mousePos).run();
                if (!PMONITOR)
                    return;
                const CBox monBox = PMONITOR->logicalBox();
                constexpr double TOP_TRIGGER_Y = 1.0;
                constexpr double TOP_MARGIN_X  = 80.0;
                if (mousePos.y <= monBox.y + TOP_TRIGGER_Y && mousePos.x >= monBox.x + TOP_MARGIN_X && mousePos.x <= monBox.x + monBox.w - TOP_MARGIN_X) {
                    m_snapMonitor      = PMONITOR;
                    m_snapBarVisible   = true;
                    m_activeSnapLayout = SNAP_LAYOUT_NONE;
                    m_activeSnapZone   = -1;
                    g_pHyprRenderer->damageMonitor(PMONITOR);
                    writeSnapStateJson();
                }
            },
            nullptr);
        g_pEventLoopManager->addTimer(m_snapTopHoverTimer);
    } else if (!m_snapTopHoverTimer->armed()) {
        m_snapTopHoverTimer->updateTimeout(TOP_DWELL_DELAY);
    }
}

void CDragStateController::disarmSnapTopHoverTimer() {
    if (m_snapTopHoverTimer && m_snapTopHoverTimer->armed())
        m_snapTopHoverTimer->updateTimeout(std::nullopt);
}

void CDragStateController::clearSnapPreview() {
    disarmSnapTopHoverTimer();
    const auto prevMon = m_snapMonitor.lock();
    const bool changed = m_snapBarVisible || m_activeSnapLayout != SNAP_LAYOUT_NONE || m_activeSnapZone != -1 || m_snapMenuStandalone;
    m_snapBarVisible     = false;
    m_snapMenuStandalone = false;
    m_snapMenuTargetWindow.reset();
    m_activeSnapLayout   = SNAP_LAYOUT_NONE;
    m_activeSnapZone     = -1;
    m_snapMonitor.reset();
    if (changed) {
        if (prevMon)
            g_pHyprRenderer->damageMonitor(prevMon);
        writeSnapStateJson();
    }
}

void CDragStateController::refreshSnapTheme() {
    static std::filesystem::file_time_type cachedMtime{};
    static bool                            hasCached   = false;
    static bool                            cachedLight = true;

    const char*                            home = std::getenv("HOME");
    if (!home || !*home) {
        m_snapLightTheme = true;
        return;
    }

    const std::filesystem::path prefPath = std::filesystem::path(home) / ".local/share/yuos/apps/desktop-shell/quiet-desktop.json";
    std::error_code             ec;
    const auto                  mtime = std::filesystem::last_write_time(prefPath, ec);
    if (ec) {
        m_snapLightTheme = true;
        return;
    }
    if (hasCached && mtime == cachedMtime) {
        m_snapLightTheme = cachedLight;
        return;
    }

    std::ifstream in(prefPath);
    if (!in.is_open()) {
        m_snapLightTheme = true;
        return;
    }
    const std::string content((std::istreambuf_iterator<char>(in)), std::istreambuf_iterator<char>());

    auto              jsonStrField = [&](std::string_view key) -> std::string {
        const std::string needle = std::format("\"{}\"", key);
        const auto        pos    = content.find(needle);
        if (pos == std::string::npos)
            return {};
        const auto colon = content.find(':', pos + needle.size());
        if (colon == std::string::npos)
            return {};
        const auto q1 = content.find('"', colon + 1);
        if (q1 == std::string::npos)
            return {};
        const auto q2 = content.find('"', q1 + 1);
        if (q2 == std::string::npos)
            return {};
        std::string val = content.substr(q1 + 1, q2 - q1 - 1);
        std::ranges::transform(val, val.begin(), [](unsigned char c) { return sc<char>(std::tolower(c)); });
        return val;
    };

    bool              light = true;
    const std::string ba    = jsonStrField("barAppearance");
    if (ba == "light" || ba == "dark") {
        light = (ba == "light");
    } else {
        const std::string preset = jsonStrField("themePreset");
        if (preset == "daylight" || preset == "light")
            light = true;
        else if (preset == "obsidian" || preset == "dark" || preset == "tokyonight" || preset == "catppuccin")
            light = false;
        else
            light = (jsonStrField("appearance") != "dark");
    }

    cachedMtime      = mtime;
    cachedLight      = light;
    hasCached        = true;
    m_snapLightTheme = light;
}

void CDragStateController::updateSnapPreview(const Vector2D& mousePos) {
    const auto PMONITOR = State::monitorState()->query().vec(mousePos).run();
    if (!PMONITOR) {
        clearSnapPreview();
        return;
    }

    const auto prevMon    = m_snapMonitor.lock();
    const bool prevBar    = m_snapBarVisible;
    const auto prevLayout = m_activeSnapLayout;
    const int  prevZone   = m_activeSnapZone;

    m_snapMonitor         = PMONITOR;
    const CBox monBox     = PMONITOR->logicalBox();
    const CBox workArea   = workAreaForMonitor(PMONITOR);
    const CBox barBox     = topSnapBarBox(workArea);

    // Require the cursor to reach the very top edge of the screen and dwell for 1 second
    // before revealing the Snap Layouts pill, preventing accidental triggers while moving windows.
    constexpr double TOP_TRIGGER_Y = 1.0;
    constexpr double TOP_MARGIN_X  = 80.0;
    const CBox       barKeepZone   = CBox{
        barBox.x - 36.0,
        monBox.y,
        barBox.w + 72.0,
        (barBox.y + barBox.h + 24.0) - monBox.y,
    };

    const bool atTopEdge = mousePos.y <= monBox.y + TOP_TRIGGER_Y && mousePos.x >= monBox.x + TOP_MARGIN_X && mousePos.x <= monBox.x + monBox.w - TOP_MARGIN_X;
    bool       barVis    = m_snapBarVisible;
    if (!barVis) {
        if (atTopEdge)
            armSnapTopHoverTimer();
        else
            disarmSnapTopHoverTimer();
    } else {
        disarmSnapTopHoverTimer();
        if (!barKeepZone.containsPoint(mousePos) &&
            (mousePos.y > monBox.y + 12.0 || mousePos.x < monBox.x + TOP_MARGIN_X || mousePos.x > monBox.x + monBox.w - TOP_MARGIN_X))
            barVis = false;
    }

    eSnapLayout newLayout = SNAP_LAYOUT_NONE;
    int         newZone   = -1;

    if (barVis) {
        for (int l = 0; l < SNAP_LAYOUT_COUNT; ++l) {
            const auto layout = sc<eSnapLayout>(l);
            const auto thumbs = thumbnailZonesForLayout(layout, barBox);
            for (size_t z = 0; z < thumbs.size(); ++z) {
                if (thumbs[z].copy().expand(2.0).containsPoint(mousePos)) {
                    newLayout = layout;
                    newZone   = sc<int>(z);
                    break;
                }
            }
            if (newLayout != SNAP_LAYOUT_NONE)
                break;
        }
    }

    if (newLayout == SNAP_LAYOUT_NONE && !barVis) {
        constexpr double CORNER_X = 24.0;
        constexpr double CORNER_Y = 24.0;
        constexpr double EDGE_X   = 8.0;

        const bool nearLeft   = mousePos.x <= monBox.x + CORNER_X;
        const bool nearRight  = mousePos.x >= monBox.x + monBox.w - CORNER_X;
        const bool nearTop    = mousePos.y <= monBox.y + CORNER_Y;
        const bool nearBottom = mousePos.y >= monBox.y + monBox.h - CORNER_Y;

        if (nearLeft && nearTop) {
            newLayout = SNAP_LAYOUT_GRID_2X2;
            newZone   = 0;
        } else if (nearRight && nearTop) {
            newLayout = SNAP_LAYOUT_GRID_2X2;
            newZone   = 1;
        } else if (nearLeft && nearBottom) {
            newLayout = SNAP_LAYOUT_GRID_2X2;
            newZone   = 2;
        } else if (nearRight && nearBottom) {
            newLayout = SNAP_LAYOUT_GRID_2X2;
            newZone   = 3;
        } else if (mousePos.x <= monBox.x + EDGE_X) {
            newLayout = SNAP_LAYOUT_HALF;
            newZone   = 0;
        } else if (mousePos.x >= monBox.x + monBox.w - EDGE_X) {
            newLayout = SNAP_LAYOUT_HALF;
            newZone   = 1;
        }
    }

    m_snapBarVisible   = barVis;
    m_activeSnapLayout = newLayout;
    m_activeSnapZone   = newZone;

    if (prevMon != PMONITOR || prevBar != m_snapBarVisible || prevLayout != m_activeSnapLayout || prevZone != m_activeSnapZone) {
        if (prevMon && prevMon != PMONITOR)
            g_pHyprRenderer->damageMonitor(prevMon);
        g_pHyprRenderer->damageMonitor(PMONITOR);
        writeSnapStateJson();
    }
}

void CDragStateController::applySnapAndStartAssist(SP<ITarget> snappedTarget, PHLMONITOR monitor, eSnapLayout layout, int zoneIdx) {
    if (!snappedTarget || !snappedTarget->window() || !monitor)
        return;

    const CBox workArea = workAreaForMonitor(monitor);
    const auto zones    = zonesForLayout(layout, workArea);
    if (zoneIdx < 0 || sc<size_t>(zoneIdx) >= zones.size())
        return;

    const auto window = snappedTarget->window();
    if (Fullscreen::controller()->isFullscreen(window))
        Fullscreen::controller()->setFullscreenMode(window, Fullscreen::FSMODE_NONE);

    if (!snappedTarget->floating())
        g_layoutManager->changeFloatingMode(snappedTarget);

    const CBox targetBox = zones[zoneIdx];
    snappedTarget->setPositionGlobal(targetBox);
    snappedTarget->warpPositionSize();
    g_layoutManager->setTargetGeom(targetBox, snappedTarget);

    Desktop::focusState()->fullWindowFocus(window, Desktop::FOCUS_REASON_DESKTOP_STATE_CHANGE);
    Desktop::windowState()->raise(window);
    snappedTarget->damageEntire();

    m_assistActive = false;
    m_assistPendingZones.clear();
    m_assistSnappedWindows.clear();
    m_assistCards.clear();
    m_assistHoveredCard = -1;
    m_snapMonitor       = monitor;
    m_assistLayout      = layout;
    m_assistSnappedWindows.push_back(window);

    for (size_t z = 0; z < zones.size(); ++z) {
        if (sc<int>(z) != zoneIdx)
            m_assistPendingZones.push_back(sc<int>(z));
    }

    rebuildSnapAssistCards();
    g_pHyprRenderer->damageMonitor(monitor);
    writeSnapStateJson();
}

void CDragStateController::rebuildSnapAssistCards() {
    m_assistCards.clear();
    m_assistHoveredCard = -1;

    const auto monitor = m_snapMonitor.lock();
    if (!monitor || m_assistPendingZones.empty() || m_assistLayout == SNAP_LAYOUT_NONE) {
        m_assistActive = false;
        return;
    }

    const auto ws = monitor->m_activeSpecialWorkspace ? monitor->m_activeSpecialWorkspace : monitor->m_activeWorkspace;
    if (!ws) {
        m_assistActive = false;
        return;
    }

    std::vector<PHLWINDOW> candidates;
    auto                   tryAdd = [&](const PHLWINDOW& w) {
        if (!w || !w->mapped() || w->isHidden() || w->backend().traits().overrideRedirect)
            return;
        if (w->m_workspace != ws)
            return;
        if (std::ranges::any_of(m_assistSnappedWindows, [&](const auto& ref) { return ref.lock() == w; }))
            return;
        if (std::ranges::contains(candidates, w))
            return;
        candidates.push_back(w);
    };

    // Order candidates by most recently focused first (matching Windows 11 Snap Assist).
    if (const auto& history = Desktop::History::windowTracker()->fullHistory(); !history.empty()) {
        for (auto it = history.rbegin(); it != history.rend() && candidates.size() < 9; ++it)
            tryAdd(it->lock());
    }
    for (const auto& w : Desktop::windowState()->windows()) {
        if (candidates.size() >= 9)
            break;
        tryAdd(w);
    }

    if (candidates.empty()) {
        m_assistActive = false;
        m_assistPendingZones.clear();
        return;
    }

    const CBox workArea = workAreaForMonitor(monitor);
    const auto zones    = zonesForLayout(m_assistLayout, workArea);
    const int  nextZone = m_assistPendingZones.front();
    if (nextZone < 0 || sc<size_t>(nextZone) >= zones.size()) {
        m_assistActive = false;
        m_assistPendingZones.clear();
        return;
    }

    m_assistActive          = true;
    refreshSnapTheme();
    const bool  light       = m_snapLightTheme;
    const CBox  zoneBox     = zones[nextZone];
    const float scale       = monitor->m_scale > 0.f ? monitor->m_scale : 1.f;
    static auto FONT_FAMILY = CConfigValue<Config::STRING>("misc:font_family");
    const auto  titleColor  = light ? CHyprColor(0.10, 0.13, 0.17, 1.0).asRGB() : CHyprColor(0.95, 0.97, 1.0, 1.0).asRGB();

    const size_t n          = candidates.size();
    const double padX       = 24.0;
    const double padY       = 24.0;
    const double gap        = 18.0;
    const double headerH    = 28.0;
    const double innerPad   = 6.0;
    const double availW     = std::max(140.0, zoneBox.w - padX * 2.0);
    const double availH     = std::max(100.0, zoneBox.h - padY * 2.0);

    int          cols       = 1;
    if (n == 1)
        cols = 1;
    else if (n == 2)
        cols = availW >= 540.0 ? 2 : 1;
    else if (n <= 4)
        cols = availW >= 420.0 ? 2 : 1;
    else if (n <= 6)
        cols = availW >= 660.0 ? 3 : 2;
    else
        cols = availW >= 600.0 ? 3 : 2;

    const int    rows     = sc<int>((n + sc<size_t>(cols) - 1) / sc<size_t>(cols));
    const double rawCellW = (availW - gap * (cols - 1)) / cols;
    const double rawCellH = (availH - gap * (rows - 1)) / std::max(1, rows);
    const double cellW    = n == 1 ? std::min(rawCellW, availW * 0.76) : (n == 2 && cols == 1 ? std::min(rawCellW, availW * 0.84) : rawCellW);
    const double cellH    = n == 1 ? std::min(rawCellH, availH * 0.56) : (n == 2 && cols == 1 ? std::min(rawCellH, availH * 0.46) : rawCellH);
    const double totalH   = rows * cellH + (rows - 1) * gap;
    const double originY  = zoneBox.y + padY + std::max(0.0, (availH - totalH) * 0.5);

    for (size_t i = 0; i < n; ++i) {
        const int    r          = sc<int>(i) / cols;
        const int    c          = sc<int>(i) % cols;
        const int    rowCount   = (r == rows - 1) ? sc<int>(n - sc<size_t>(r) * sc<size_t>(cols)) : cols;
        const double rowW       = rowCount * cellW + (rowCount - 1) * gap;
        const double rowOriginX = zoneBox.x + padX + std::max(0.0, (availW - rowW) * 0.5);
        const double cellX      = rowOriginX + c * (cellW + gap);
        const double cellY      = originY + r * (cellH + gap);

        const auto&  win        = candidates[i];
        Vector2D     winSize    = win->size(Desktop::View::IGeometric::GEOMETRIC_CURRENT);
        if (winSize.x < 10.0 || winSize.y < 10.0)
            winSize = {960.0, 640.0};
        const double aspect    = std::clamp(winSize.x / winSize.y, 0.45, 2.6);
        const double maxThumbW = std::max(64.0, cellW - innerPad * 2.0);
        const double maxThumbH = std::max(44.0, cellH - headerH - innerPad);
        double       tw        = maxThumbW;
        double       th        = tw / aspect;
        if (th > maxThumbH) {
            th = maxThumbH;
            tw = th * aspect;
        }
        const double cw       = tw + innerPad * 2.0;
        const double ch       = headerH + th + innerPad;
        const CBox   cardBox  = CBox{cellX + (cellW - cw) * 0.5, cellY + (cellH - ch) * 0.5, cw, ch}.round();
        const CBox   thumbBox = CBox{cardBox.x + innerPad, cardBox.y + headerH, cardBox.w - innerPad * 2.0, cardBox.h - headerH - innerPad}.round();

        std::string  title    = win->metadata().title();
        if (title.empty()) {
            title = win->metadata().appID();
            if (title.empty())
                title = "Window";
        }

        auto thumbFB  = g_pHyprRenderer->renderWindowThumbnail(win, monitor);
        auto titleTex = g_pHyprRenderer->renderText(Hyprgraphics::CTextResource::STextResourceData{
            .text      = title,
            .font      = *FONT_FAMILY,
            .fontSize  = sc<size_t>(std::round(12.f * scale)),
            .color     = titleColor,
            .maxSize   = Vector2D{std::max(40.0, (cardBox.w - 20.0) * scale), sc<double>(std::round(18.f * scale))},
            .ellipsize = true,
            .wrap      = false,
        });

        m_assistCards.push_back(SSnapAssistCard{
            .window    = win,
            .box       = cardBox,
            .thumbBox  = thumbBox,
            .title     = std::move(title),
            .thumbFB   = std::move(thumbFB),
            .titleTex  = titleTex,
            .titleSize = titleTex ? titleTex->m_size : Vector2D{},
        });
    }
}

bool CDragStateController::snapAssistActive() const {
    return m_assistActive || m_snapMenuStandalone;
}

void CDragStateController::onSnapAssistHover(const Vector2D& mousePos) {
    const auto monitor = m_snapMonitor.lock();
    if (!monitor)
        return;

    if (m_snapMenuStandalone) {
        const CBox workArea = workAreaForMonitor(monitor);
        const CBox barBox   = topSnapBarBox(workArea);
        eSnapLayout hoveredLayout = SNAP_LAYOUT_NONE;
        int         hoveredZone   = -1;
        for (int l = 0; l < SNAP_LAYOUT_COUNT; ++l) {
            const auto layout = sc<eSnapLayout>(l);
            const auto thumbs = thumbnailZonesForLayout(layout, barBox);
            for (size_t z = 0; z < thumbs.size(); ++z) {
                if (thumbs[z].copy().expand(2.0).containsPoint(mousePos)) {
                    hoveredLayout = layout;
                    hoveredZone   = sc<int>(z);
                    break;
                }
            }
            if (hoveredLayout != SNAP_LAYOUT_NONE)
                break;
        }
        if (hoveredLayout != m_activeSnapLayout || hoveredZone != m_activeSnapZone) {
            m_activeSnapLayout = hoveredLayout;
            m_activeSnapZone   = hoveredZone;
            g_pHyprRenderer->damageMonitor(monitor);
            writeSnapStateJson();
        }
        return;
    }

    if (!m_assistActive)
        return;

    int hovered = -1;
    for (size_t i = 0; i < m_assistCards.size(); ++i) {
        if (m_assistCards[i].box.containsPoint(mousePos)) {
            hovered = sc<int>(i);
            break;
        }
    }
    if (hovered != m_assistHoveredCard) {
        m_assistHoveredCard = hovered;
        g_pHyprRenderer->damageMonitor(monitor);
    }
}

bool CDragStateController::onSnapAssistClick(const Vector2D& mousePos, uint32_t button) {
    const auto monitor = m_snapMonitor.lock();
    if (!monitor) {
        dismissSnapAssist();
        return false;
    }

    if (m_snapMenuStandalone) {
        if (button == 272 && m_activeSnapLayout != SNAP_LAYOUT_NONE && m_activeSnapZone >= 0) {
            const auto win    = m_snapMenuTargetWindow.lock();
            const auto layout = m_activeSnapLayout;
            const int  zone   = m_activeSnapZone;
            clearSnapPreview();
            if (win && validMapped(win)) {
                applySnapAndStartAssist(win->layoutTarget(), monitor, layout, zone);
                return true;
            }
        }
        clearSnapPreview();
        return true;
    }

    if (!m_assistActive)
        return false;

    if (button != 272) {
        dismissSnapAssist();
        return true;
    }

    for (size_t i = 0; i < m_assistCards.size(); ++i) {
        if (m_assistCards[i].box.containsPoint(mousePos)) {
            const auto chosen = m_assistCards[i].window.lock();
            const CBox workArea = workAreaForMonitor(monitor);
            const auto zones    = zonesForLayout(m_assistLayout, workArea);
            const int  zoneIdx  = m_assistPendingZones.front();
            m_assistPendingZones.erase(m_assistPendingZones.begin());

            if (chosen && validMapped(chosen) && zoneIdx >= 0 && sc<size_t>(zoneIdx) < zones.size()) {
                if (Fullscreen::controller()->isFullscreen(chosen))
                    Fullscreen::controller()->setFullscreenMode(chosen, Fullscreen::FSMODE_NONE);
                if (!chosen->isFloating())
                    g_layoutManager->changeFloatingMode(chosen->layoutTarget());
                const CBox targetBox = zones[zoneIdx];
                chosen->layoutTarget()->setPositionGlobal(targetBox);
                chosen->layoutTarget()->warpPositionSize();
                g_layoutManager->setTargetGeom(targetBox, chosen->layoutTarget());
                Desktop::windowState()->raise(chosen);
                Desktop::focusState()->fullWindowFocus(chosen, Desktop::FOCUS_REASON_DESKTOP_STATE_CHANGE);
                chosen->layoutTarget()->damageEntire();
                m_assistSnappedWindows.push_back(chosen);
            }

            if (m_assistPendingZones.empty()) {
                dismissSnapAssist();
            } else {
                rebuildSnapAssistCards();
                g_pHyprRenderer->damageMonitor(monitor);
                writeSnapStateJson();
            }
            return true;
        }
    }

    dismissSnapAssist();
    return false;
}

void CDragStateController::dismissSnapAssist() {
    const auto monitor = m_snapMonitor.lock();
    const bool wasActive = m_assistActive || m_snapMenuStandalone;
    m_assistActive       = false;
    m_assistLayout       = SNAP_LAYOUT_NONE;
    m_assistPendingZones.clear();
    m_assistSnappedWindows.clear();
    m_assistCards.clear();
    m_assistHoveredCard = -1;
    if (m_snapMenuStandalone)
        clearSnapPreview();
    if (wasActive) {
        if (monitor)
            g_pHyprRenderer->damageMonitor(monitor);
        writeSnapStateJson();
    }
}

bool CDragStateController::handleSnapCommand(std::string_view cmd) {
    const auto window  = Desktop::focusState()->window();
    const auto monitor = Desktop::focusState()->monitor();
    if (!window || !validMapped(window) || !monitor)
        return false;

    if (cmd == "menu") {
        dismissSnapAssist();
        refreshSnapTheme();
        m_snapMonitor          = monitor;
        m_snapBarVisible       = true;
        m_snapMenuStandalone   = true;
        m_snapMenuTargetWindow = window;
        m_activeSnapLayout     = SNAP_LAYOUT_HALF;
        m_activeSnapZone       = 0;
        g_pHyprRenderer->damageMonitor(monitor);
        writeSnapStateJson();
        return true;
    }

    eSnapLayout layout  = SNAP_LAYOUT_NONE;
    int         zoneIdx = -1;
    if (cmd == "left") {
        layout  = SNAP_LAYOUT_HALF;
        zoneIdx = 0;
    } else if (cmd == "right") {
        layout  = SNAP_LAYOUT_HALF;
        zoneIdx = 1;
    } else if (cmd == "primary") {
        layout  = SNAP_LAYOUT_PRIMARY_SECONDARY;
        zoneIdx = 0;
    } else if (cmd == "secondary") {
        layout  = SNAP_LAYOUT_PRIMARY_SECONDARY;
        zoneIdx = 1;
    } else if (cmd == "col1") {
        layout  = SNAP_LAYOUT_THREE_COLUMNS;
        zoneIdx = 0;
    } else if (cmd == "col2") {
        layout  = SNAP_LAYOUT_THREE_COLUMNS;
        zoneIdx = 1;
    } else if (cmd == "col3") {
        layout  = SNAP_LAYOUT_THREE_COLUMNS;
        zoneIdx = 2;
    } else if (cmd == "tl") {
        layout  = SNAP_LAYOUT_GRID_2X2;
        zoneIdx = 0;
    } else if (cmd == "tr") {
        layout  = SNAP_LAYOUT_GRID_2X2;
        zoneIdx = 1;
    } else if (cmd == "bl") {
        layout  = SNAP_LAYOUT_GRID_2X2;
        zoneIdx = 2;
    } else if (cmd == "br") {
        layout  = SNAP_LAYOUT_GRID_2X2;
        zoneIdx = 3;
    } else if (cmd == "escape") {
        dismissSnapAssist();
        return true;
    } else {
        return false;
    }

    dismissSnapAssist();
    applySnapAndStartAssist(window->layoutTarget(), monitor, layout, zoneIdx);
    return true;
}

void CDragStateController::writeSnapStateJson() const {
    const char* home = std::getenv("HOME");
    if (!home || !*home)
        return;
    std::error_code ec;
    std::filesystem::path dir = std::filesystem::path(home) / ".local/share/yuos/apps/desktop-shell";
    std::filesystem::create_directories(dir, ec);
    std::filesystem::path file = dir / "snap-state.json";
    std::ofstream out(file, std::ios::trunc);
    if (!out.is_open())
        return;
    out << std::format(
        "{{\"barVisible\":{},\"activeLayout\":{},\"activeZone\":{},\"assistActive\":{},\"pendingZones\":{}}}\n",
        m_snapBarVisible ? "true" : "false",
        sc<int>(m_activeSnapLayout),
        m_activeSnapZone,
        m_assistActive ? "true" : "false",
        m_assistPendingZones.size());
}

void CDragStateController::drawSnapOverlay(Render::CRenderContext& ctx, PHLMONITOR monitor) {
    if (!monitor || monitor != m_snapMonitor.lock())
        return;

    const float scale    = monitor->m_scale > 0.f ? monitor->m_scale : 1.f;
    const CBox  workArea = workAreaForMonitor(monitor);
    const bool  light    = m_snapLightTheme;

    auto toPixelBox = [&](const CBox& logical) -> CBox {
        return logical.copy().translate(-monitor->m_position).scale(scale).round();
    };

    auto drawFill = [&](const CBox& logical, const CHyprColor& fill, int roundLogical, bool blur = false, float blurA = 1.f, float roundingPower = 2.2f) {
        const CBox pxBox   = toPixelBox(logical);
        const int  roundPx = sc<int>(std::round(roundLogical * scale));

        CRectPassElement::SRectData rectData;
        rectData.box           = pxBox;
        rectData.color         = fill;
        rectData.round         = roundPx;
        rectData.roundingPower = roundingPower;
        rectData.blur          = blur;
        rectData.xray          = false;
        rectData.blurA         = blurA;
        ctx.m_pass.add(makeUnique<CRectPassElement>(std::move(rectData)));
    };

    auto drawBorder = [&](const CBox& logical, Config::CGradientValueData grad, int roundLogical, int borderLogical, float roundingPower = 2.2f) {
        if (borderLogical <= 0)
            return;
        const CBox pxBox   = toPixelBox(logical);
        const int  roundPx = sc<int>(std::round(roundLogical * scale));

        CBorderPassElement::SBorderData borderData;
        borderData.box           = pxBox;
        borderData.grad1         = std::move(grad);
        borderData.round         = roundPx;
        borderData.outerRound    = -1;
        borderData.roundingPower = roundingPower;
        borderData.borderSize    = borderLogical;
        borderData.a             = 1.f;
        ctx.m_pass.add(makeUnique<CBorderPassElement>(std::move(borderData)));
    };

    // 1. macOS Sequoia-style translucent frosted "ghost frame" preview on the target zone
    if (m_activeSnapLayout != SNAP_LAYOUT_NONE && m_activeSnapZone >= 0) {
        const auto zones = zonesForLayout(m_activeSnapLayout, workArea);
        if (sc<size_t>(m_activeSnapZone) < zones.size()) {
            const CBox& zone = zones[m_activeSnapZone];
            drawFill(
                zone,
                light ? CHyprColor(0.98, 0.99, 1.0, 0.28) : CHyprColor(0.88, 0.93, 1.0, 0.14),
                14,
                true,
                0.72f,
                2.4f
            );
            if (light) {
                drawBorder(zone.copy().expand(2.0), Config::CGradientValueData{CHyprColor(0.06, 0.10, 0.18, 0.18)}, 16, 1, 2.4f);
                drawBorder(zone, Config::CGradientValueData{CHyprColor(1.0, 1.0, 1.0, 0.90)}, 14, 2, 2.4f);
            } else {
                drawBorder(zone, Config::CGradientValueData{CHyprColor(1.0, 1.0, 1.0, 0.46)}, 14, 2, 2.4f);
            }
        }
    }

    // 2. macOS Liquid Glass floating Top Snap Layouts Pill (1:1, 2:1, 1:1:1, 2x2 Grid)
    if (m_snapBarVisible) {
        const CBox barBox = topSnapBarBox(workArea);

        // Soft two-layer ambient elevation shadow beneath the frosted glass pill
        drawFill(
            CBox{barBox.x - 6.0, barBox.y + 1.0, barBox.w + 12.0, barBox.h + 10.0},
            CHyprColor(0.04, 0.06, 0.12, light ? 0.07 : 0.22),
            22,
            false,
            1.f,
            2.4f
        );
        drawFill(
            CBox{barBox.x - 2.0, barBox.y + 1.0, barBox.w + 4.0, barBox.h + 3.0},
            CHyprColor(0.04, 0.06, 0.12, light ? 0.09 : 0.28),
            19,
            false,
            1.f,
            2.4f
        );

        // Live Kawase frosted glass body + specular glass rim
        drawFill(
            barBox,
            light ? CHyprColor(0.975, 0.982, 0.992, 0.72) : CHyprColor(0.16, 0.18, 0.23, 0.62),
            18,
            true,
            1.f,
            2.4f
        );
        if (light) {
            drawBorder(
                barBox.copy().expand(-1.0),
                Config::CGradientValueData{
                    std::vector<CHyprColor>{CHyprColor(1.0, 1.0, 1.0, 0.92), CHyprColor(1.0, 1.0, 1.0, 0.30)},
                    std::numbers::pi_v<float> * 0.5f,
                },
                17,
                1,
                2.4f
            );
            drawBorder(barBox, Config::CGradientValueData{CHyprColor(0.06, 0.09, 0.15, 0.14)}, 18, 1, 2.4f);
        } else {
            drawBorder(
                barBox,
                Config::CGradientValueData{
                    std::vector<CHyprColor>{CHyprColor(1.0, 1.0, 1.0, 0.32), CHyprColor(1.0, 1.0, 1.0, 0.14)},
                    std::numbers::pi_v<float> * 0.5f,
                },
                18,
                1,
                2.4f
            );
        }

        for (int l = 0; l < SNAP_LAYOUT_COUNT; ++l) {
            const auto layout = sc<eSnapLayout>(l);
            const auto thumbs = thumbnailZonesForLayout(layout, barBox);
            for (size_t z = 0; z < thumbs.size(); ++z) {
                const bool       active = (m_activeSnapLayout == layout && m_activeSnapZone == sc<int>(z));
                const CHyprColor tileFill =
                    active ? CHyprColor(0.0, 0.36, 1.0, light ? 0.88 : 0.90)
                           : (light ? CHyprColor(0.09, 0.13, 0.21, 0.09) : CHyprColor(1.0, 1.0, 1.0, 0.14));
                const CHyprColor tileBorder =
                    active ? (light ? CHyprColor(0.0, 0.36, 1.0, 0.98) : CHyprColor(0.45, 0.72, 1.0, 0.95))
                           : (light ? CHyprColor(0.09, 0.13, 0.21, 0.22) : CHyprColor(1.0, 1.0, 1.0, 0.24));
                drawFill(thumbs[z], tileFill, 6, false, 1.f, 2.2f);
                drawBorder(thumbs[z], Config::CGradientValueData{tileBorder}, 6, 1, 2.2f);
            }
        }
    }

    // 3. Windows 11-style Snap Assist live window thumbnail grid inside the remaining empty zone
    if (m_assistActive && !m_assistPendingZones.empty() && m_assistLayout != SNAP_LAYOUT_NONE) {
        const auto zones   = zonesForLayout(m_assistLayout, workArea);
        const int  zoneIdx = m_assistPendingZones.front();
        if (zoneIdx >= 0 && sc<size_t>(zoneIdx) < zones.size()) {
            const CBox zoneBox = zones[zoneIdx];
            drawFill(
                zoneBox,
                light ? CHyprColor(0.95, 0.96, 0.99, 0.48) : CHyprColor(0.10, 0.12, 0.17, 0.48),
                16,
                true,
                0.88f,
                2.4f
            );
            drawBorder(
                zoneBox,
                Config::CGradientValueData{light ? CHyprColor(0.08, 0.12, 0.20, 0.14) : CHyprColor(1.0, 1.0, 1.0, 0.16)},
                16,
                1,
                2.4f
            );

            for (size_t i = 0; i < m_assistCards.size(); ++i) {
                const auto& card    = m_assistCards[i];
                const bool  hovered = (sc<int>(i) == m_assistHoveredCard);

                // Subtle soft drop shadow beneath each thumbnail card
                drawFill(
                    CBox{card.box.x - 2.0, card.box.y + 2.0, card.box.w + 4.0, card.box.h + 4.0},
                    CHyprColor(0.04, 0.06, 0.12, light ? (hovered ? 0.13 : 0.08) : (hovered ? 0.34 : 0.24)),
                    14,
                    false,
                    1.f,
                    2.2f
                );

                // Frosted glass card frame
                const CHyprColor cardFill =
                    light ? (hovered ? CHyprColor(0.99, 0.995, 1.0, 0.94) : CHyprColor(0.975, 0.982, 0.992, 0.86))
                          : (hovered ? CHyprColor(0.20, 0.23, 0.30, 0.88) : CHyprColor(0.14, 0.16, 0.22, 0.80));
                const CHyprColor cardBorder =
                    hovered ? CHyprColor(0.0, 0.36, 1.0, 0.96)
                            : (light ? CHyprColor(0.08, 0.12, 0.20, 0.16) : CHyprColor(1.0, 1.0, 1.0, 0.18));
                drawFill(card.box, cardFill, 12, false, 1.f, 2.2f);
                drawBorder(card.box, Config::CGradientValueData{cardBorder}, 12, hovered ? 2 : 1, 2.2f);

                // Compact window title in the 28px card header
                const CBox pxCard = toPixelBox(card.box);
                if (card.titleTex) {
                    const double titleY = pxCard.y + std::max(4.0 * scale, (28.0 * scale - card.titleSize.y) * 0.5);
                    CTexPassElement::SRenderData titleData;
                    titleData.tex = card.titleTex;
                    titleData.box = {Vector2D{pxCard.x + 10.0 * scale, titleY}.round(), card.titleSize};
                    titleData.a   = 1.f;
                    ctx.m_pass.add(makeUnique<CTexPassElement>(std::move(titleData)));
                }

                // Live captured window thumbnail (aspect-preserved with rounded corners)
                const auto thumbTex = card.thumbFB ? card.thumbFB->getTexture() : nullptr;
                if (thumbTex && thumbTex->ok()) {
                    const CBox pxThumb = toPixelBox(card.thumbBox);
                    CTexPassElement::SRenderData thumbData;
                    thumbData.tex           = thumbTex;
                    thumbData.box           = pxThumb;
                    thumbData.a             = 1.f;
                    thumbData.round         = sc<int>(std::round(7.0 * scale));
                    thumbData.roundingPower = 2.2f;
                    ctx.m_pass.add(makeUnique<CTexPassElement>(std::move(thumbData)));
                } else {
                    drawFill(
                        card.thumbBox,
                        light ? CHyprColor(0.09, 0.13, 0.21, 0.07) : CHyprColor(1.0, 1.0, 1.0, 0.08),
                        7,
                        false,
                        1.f,
                        2.2f
                    );
                }
                drawBorder(
                    card.thumbBox,
                    Config::CGradientValueData{light ? CHyprColor(0.08, 0.12, 0.20, 0.10) : CHyprColor(1.0, 1.0, 1.0, 0.12)},
                    7,
                    1,
                    2.2f
                );
            }
        }
    }
}

