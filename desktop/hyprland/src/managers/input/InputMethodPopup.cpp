#include "InputMethodPopup.hpp"
#include "InputManager.hpp"
#include "../../Compositor.hpp"
#include "../../protocols/FractionalScale.hpp"
#include "../../protocols/InputMethodV2.hpp"
#include "../../protocols/core/Compositor.hpp"
#include "../../output/Monitor.hpp"
#include "../../state/MonitorState.hpp"
#include "../../render/Renderer.hpp"
#include <algorithm>

CInputPopup::CInputPopup(SP<CInputMethodPopupV2> popup_) : m_popup(popup_) {
    m_listeners.commit  = popup_->m_events.commit.listen([this] { onCommit(); });
    m_listeners.map     = popup_->m_events.map.listen([this] { onMap(); });
    m_listeners.unmap   = popup_->m_events.unmap.listen([this] { onUnmap(); });
    m_listeners.destroy = popup_->m_events.destroy.listen([this] { onDestroy(); });
    m_surface           = Desktop::View::CWLSurface::create();
    m_surface->assign(popup_->surface());

    if (m_surface && m_surface->resource()) {
        const auto OWNER     = queryOwner();
        const auto PARENTBOX = OWNER ? OWNER->getSurfaceBoxGlobal().value_or(CBox{0, 0, 500, 500}) : CBox{0, 0, 500, 500};
        if (const auto PMONITOR = State::monitorState()->query().vec(PARENTBOX.middle()).run(); PMONITOR) {
            m_surface->resource()->enter(PMONITOR->m_self.lock());
            PROTO::fractional->sendScale(m_surface->resource(), PMONITOR->m_scale);
            m_lastMonitor = PMONITOR->m_id;
        }
    }
}

SP<Desktop::View::CWLSurface> CInputPopup::queryOwner() {
    const auto FOCUSED = g_pInputManager->m_relay.getFocusedTextInput();

    if (!FOCUSED)
        return nullptr;

    return Desktop::View::CWLSurface::fromResource(FOCUSED->focusedSurface());
}

void CInputPopup::onDestroy() {
    g_pInputManager->m_relay.removePopup(this);
}

void CInputPopup::onMap() {
    LOG(Log::DEBUG, "Mapped an IME Popup");

    updateBox();
    damageEntire();

    const auto PMONITOR = State::monitorState()->query().vec(globalBox().middle()).run();

    if (!PMONITOR)
        return;

    PROTO::fractional->sendScale(m_surface->resource(), PMONITOR->m_scale);
}

void CInputPopup::onUnmap() {
    LOG(Log::DEBUG, "Unmapped an IME Popup");

    damageEntire();
}

void CInputPopup::onCommit() {
    updateBox();
}

void CInputPopup::damageEntire() {
    const auto OWNER = queryOwner();

    if (!OWNER) {
        LOG(Log::ERR, "BUG THIS: No owner in imepopup::damageentire");
        return;
    }
    CBox box = globalBox();
    g_pHyprRenderer->damageBox(box);
}

void CInputPopup::damageSurface() {
    const auto OWNER = queryOwner();

    if (!OWNER) {
        LOG(Log::ERR, "BUG THIS: No owner in imepopup::damagesurface");
        return;
    }

    Vector2D pos = globalBox().pos();
    g_pHyprRenderer->damageSurface(m_surface->resource(), pos.x, pos.y);
}

void CInputPopup::updateBox() {
    if (!m_popup->m_mapped)
        return;

    const auto OWNER      = queryOwner();
    const auto PFOCUSEDTI = g_pInputManager->m_relay.getFocusedTextInput();

    if (!PFOCUSEDTI)
        return;

    bool cursorRect      = PFOCUSEDTI->hasCursorRectangle();
    CBox cursorBoxParent = PFOCUSEDTI->cursorBox();

    CBox parentBox;

    if (!OWNER)
        parentBox = {0, 0, 500, 500};
    else
        parentBox = OWNER->getSurfaceBoxGlobal().value_or(CBox{0, 0, 500, 500});

    Vector2D currentPopupSize = m_surface->resource()->m_current.size;

    if (!cursorRect) {
        const Vector2D MOUSE = g_pInputManager->getMouseCoordsInternal();
        if (parentBox.containsPoint(MOUSE)) {
            cursorBoxParent = CBox{Vector2D{MOUSE.x - parentBox.x, MOUSE.y - parentBox.y}, Vector2D{1.0, 20.0}};
        } else {
            const double FALLBACK_X = std::max(0.0, (parentBox.w - currentPopupSize.x) / 2.0);
            const double FALLBACK_Y = std::max(0.0, parentBox.h - currentPopupSize.y - 24.0);
            cursorBoxParent         = CBox{Vector2D{FALLBACK_X, FALLBACK_Y}, Vector2D{1.0, 0.0}};
        }
    }

    PHLMONITOR pMonitor = State::monitorState()->query().vec(parentBox.middle()).run();
    if (!pMonitor)
        return;

    Vector2D popupOffset(0, 0);

    if (parentBox.y + cursorBoxParent.y + cursorBoxParent.height + currentPopupSize.y > pMonitor->m_position.y + pMonitor->m_size.y)
        popupOffset.y = -currentPopupSize.y;
    else
        popupOffset.y = cursorBoxParent.height;

    const double POPUP_GLOBAL_Y = parentBox.y + cursorBoxParent.y + popupOffset.y;
    if (POPUP_GLOBAL_Y < pMonitor->m_position.y)
        popupOffset.y += pMonitor->m_position.y - POPUP_GLOBAL_Y;

    const double POPUP_OVERFLOW_R = parentBox.x + cursorBoxParent.x + currentPopupSize.x - (pMonitor->m_position.x + pMonitor->m_size.x);
    if (POPUP_OVERFLOW_R > 0)
        popupOffset.x -= POPUP_OVERFLOW_R;

    const double POPUP_GLOBAL_X = parentBox.x + cursorBoxParent.x + popupOffset.x;
    if (POPUP_GLOBAL_X < pMonitor->m_position.x)
        popupOffset.x += pMonitor->m_position.x - POPUP_GLOBAL_X;

    CBox cursorBoxLocal({-popupOffset.x, -popupOffset.y}, cursorBoxParent.size());
    m_popup->sendInputRectangle(cursorBoxLocal);

    CBox       popupBoxParent(cursorBoxParent.pos() + popupOffset, currentPopupSize);
    const bool boxChanged = popupBoxParent != m_lastBoxLocal;
    if (boxChanged)
        damageEntire(); // damage the old location before updating

    m_lastBoxLocal = popupBoxParent;

    // Since a redraw request is not always sent when only the position is updated,
    // a manual redraw may be required in some cases.
    if (boxChanged)
        damageEntire();

    damageSurface();

    if (pMonitor->m_id != m_lastMonitor) {
        const auto PML = State::monitorState()->query().id(m_lastMonitor).run();

        if (PML)
            m_surface->resource()->leave(PML->m_self.lock());

        m_surface->resource()->enter(pMonitor->m_self.lock());
        PROTO::fractional->sendScale(m_surface->resource(), pMonitor->m_scale);

        m_lastMonitor = pMonitor->m_id;
    }
}

CBox CInputPopup::globalBox() {
    const auto OWNER = queryOwner();

    if (!OWNER) {
        LOG(Log::ERR, "BUG THIS: No owner in imepopup::globalbox");
        return {};
    }
    CBox parentBox = OWNER->getSurfaceBoxGlobal().value_or(CBox{0, 0, 500, 500});

    return m_lastBoxLocal.copy().translate(parentBox.pos());
}

bool CInputPopup::isVecInPopup(const Vector2D& point) {
    return m_popup->m_mapped && globalBox().containsPoint(point);
}

SP<CWLSurfaceResource> CInputPopup::getSurface() {
    return m_surface->resource();
}

bool CInputPopup::shouldBeRendered() {
    const auto OWNER = queryOwner();

    if (!OWNER)
        return false;

    const auto KB_FOCUS = g_pSeatManager->m_state.keyboardFocus;
    return KB_FOCUS && KB_FOCUS == OWNER->resource();
}
