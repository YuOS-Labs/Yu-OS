#include "CHyprServerTitlebarDecoration.hpp"

#include "../../Compositor.hpp"
#include "../../config/ConfigValue.hpp"
#include "../../config/shared/actions/ConfigActions.hpp"
#include "../../desktop/state/FocusState.hpp"
#include "../../desktop/view/window/Window.hpp"
#include "../../desktop/view/window/WindowPresentation.hpp"
#include "../../layout/LayoutManager.hpp"
#include "../../layout/supplementary/DragController.hpp"
#include "../../managers/fullscreen/FullscreenController.hpp"
#include "../Renderer.hpp"
#include "../WindowRenderPresentation.hpp"
#include "../pass/RectPassElement.hpp"
#include "../pass/TexPassElement.hpp"

#include <algorithm>
#include <utility>

using namespace Render;
using namespace Desktop::View;

static constexpr double TITLEBAR_HEIGHT = 32.0;
static constexpr double BUTTON_WIDTH    = 42.0;

CHyprServerTitlebarDecoration::CHyprServerTitlebarDecoration(PHLWINDOW window) : IHyprWindowDecoration(window), m_window(window) {}

SDecorationPositioningInfo CHyprServerTitlebarDecoration::getPositioningInfo() {
    SDecorationPositioningInfo info;
    info.policy   = DECORATION_POSITION_STICKY;
    info.edges    = DECORATION_EDGE_TOP;
    info.priority = 100;
    info.reserved = true;

    const auto window = m_window.lock();
    if (window && !Fullscreen::controller()->isPresentedFullscreen(window, Fullscreen::FSMODE_FULLSCREEN))
        info.desiredExtents = {Vector2D{0.0, TITLEBAR_HEIGHT}, Vector2D{0.0, 0.0}};

    return info;
}

void CHyprServerTitlebarDecoration::onPositioningReply(const SDecorationPositioningReply& reply) {
    m_assignedBox = reply.assignedGeometry;
}

void CHyprServerTitlebarDecoration::draw(CRenderContext& ctx, PHLMONITOR monitor, float const& alpha, const SWindowRenderPresentation& presentation) {
    const auto window = m_window.lock();
    if (!window || !monitor || Fullscreen::controller()->isPresentedFullscreen(window, Fullscreen::FSMODE_FULLSCREEN))
        return;

    auto box = assignedBoxGlobal(presentation);
    box.translate(presentation.floatingOffset - monitor->m_position).scale(monitor->m_scale).round();
    if (box.empty())
        return;

    const bool active = Desktop::focusState()->isWindowActive(window);
    static auto DARK  = CConfigValue<Config::BOOL>("decoration:titlebar_dark");
    const bool  dark  = *DARK;
    CHyprColor background = dark ? (active ? CHyprColor(0xFF252932) : CHyprColor(0xFF30343D)) : (active ? CHyprColor(0xFFF3F4F6) : CHyprColor(0xFFE9EBEE));
    background.a *= alpha;

    CRectPassElement::SRectData backgroundData;
    backgroundData.box                   = box;
    backgroundData.color                 = background;
    backgroundData.round                 = sc<int>(window->presentation().rounding() * monitor->m_scale);
    backgroundData.roundingPower         = window->presentation().roundingPower();
    backgroundData.workspacePresentation = presentation;
    g_pHyprRenderer->addPassElement(ctx, makeUnique<CRectPassElement>(backgroundData));

    auto squareBottom = backgroundData;
    squareBottom.box.y += box.h / 2.0;
    squareBottom.box.h /= 2.0;
    squareBottom.round = 0;
    g_pHyprRenderer->addPassElement(ctx, makeUnique<CRectPassElement>(squareBottom));

    const double separatorHeight = std::max(1.0, sc<double>(monitor->m_scale));
    CRectPassElement::SRectData separator;
    separator.box                   = {box.x, box.y + box.h - separatorHeight, box.w, separatorHeight};
    separator.color                 = dark ? CHyprColor(0x40000000) : CHyprColor(0x1F000000);
    separator.color.a *= alpha;
    separator.workspacePresentation = presentation;
    g_pHyprRenderer->addPassElement(ctx, makeUnique<CRectPassElement>(separator));

    const double titleWidth = std::max(1.0, m_assignedBox.w - BUTTON_WIDTH * m_buttonTextures.size() - 24.0);
    refreshTextures(monitor->m_scale, titleWidth, dark);

    if (m_titleTexture && m_titleTexture->ok()) {
        CTexPassElement::SRenderData title;
        title.tex                   = m_titleTexture;
        title.box                   = {box.x + 12.0 * monitor->m_scale, box.y + (box.h - m_titleTexture->m_size.y) / 2.0, m_titleTexture->m_size.x,
                                       m_titleTexture->m_size.y};
        title.a                     = alpha * (active ? 1.0F : 0.78F);
        title.workspacePresentation = presentation;
        g_pHyprRenderer->addPassElement(ctx, makeUnique<CTexPassElement>(std::move(title)));
    }

    const double iconsStart = box.x + box.w - BUTTON_WIDTH * m_buttonTextures.size() * monitor->m_scale;
    for (size_t i = 0; i < m_buttonTextures.size(); ++i) {
        const auto& texture = m_buttonTextures[i];
        if (!texture || !texture->ok())
            continue;

        CTexPassElement::SRenderData icon;
        icon.tex                   = texture;
        icon.box                   = {iconsStart + (i + 0.5) * BUTTON_WIDTH * monitor->m_scale - texture->m_size.x / 2.0,
                                      box.y + (box.h - texture->m_size.y) / 2.0, texture->m_size.x, texture->m_size.y};
        icon.a                     = alpha * (active ? 1.0F : 0.78F);
        icon.workspacePresentation = presentation;
        g_pHyprRenderer->addPassElement(ctx, makeUnique<CTexPassElement>(std::move(icon)));
    }
}

eDecorationType CHyprServerTitlebarDecoration::getDecorationType() {
    return DECORATION_SERVER_TITLEBAR;
}

void CHyprServerTitlebarDecoration::updateWindow(PHLWINDOW) {
    damageEntire();
}

void CHyprServerTitlebarDecoration::damageEntire() {
    if (const auto window = m_window.lock())
        g_pHyprRenderer->damageBox(assignedBoxGlobal(window->presentation().renderPresentation()).translate(window->presentation().floatingOffset()));
}

bool CHyprServerTitlebarDecoration::onInputOnDeco(eInputType type, const Vector2D& coordinates, std::any data) {
    if (type == INPUT_TYPE_BUTTON)
        return onButton(coordinates, std::any_cast<const IPointer::SButtonEvent&>(data));

    if (type != INPUT_TYPE_DRAG_START)
        return false;

    const auto window = m_window.lock();
    if (!window)
        return false;

    const auto box = assignedBoxGlobal(window->presentation().renderPresentation());
    const double x = coordinates.x - box.x;
    if (x >= box.w - BUTTON_WIDTH * m_buttonTextures.size())
        return true;

    if (!Desktop::focusState()->isWindowActive(window))
        Desktop::focusState()->rawWindowFocus(window, Desktop::FOCUS_REASON_CLICK);

    g_layoutManager->dragController()->dragBegin(window->layoutTarget(), MBIND_MOVE);
    return true;
}

eDecorationLayer CHyprServerTitlebarDecoration::getDecorationLayer() {
    return DECORATION_LAYER_OVER;
}

uint64_t CHyprServerTitlebarDecoration::getDecorationFlags() {
    return DECORATION_ALLOWS_MOUSE_INPUT | DECORATION_PART_OF_MAIN_WINDOW;
}

void CHyprServerTitlebarDecoration::onWindowFocus() {
    damageEntire();
}

CBox CHyprServerTitlebarDecoration::assignedBoxGlobal(const SWindowRenderPresentation& presentation) const {
    CBox box = m_assignedBox;
    box.translate(g_pDecorationPositioner->getEdgeDefinedPoint(DECORATION_EDGE_TOP, m_window));
    box.translate(presentation.workspaceOffset);
    return box;
}

void CHyprServerTitlebarDecoration::refreshTextures(double scale, double titleWidth, bool dark) {
    const auto window = m_window.lock();
    if (!window)
        return;

    const auto& title = window->metadata().title();
    if (m_cachedTitle == title && m_cachedScale == scale && m_cachedTitleWidth == titleWidth && m_cachedDark == dark)
        return;

    static auto FALLBACK_FONT = CConfigValue<std::string>("misc:font_family");
    const auto fontSize       = std::max(1, sc<int>(13.0 * scale));
    const auto maxWidth       = std::max(1, sc<int>(titleWidth * scale));
    const auto buttonWidth    = std::max(1, sc<int>(BUTTON_WIDTH * scale));
    const auto foreground     = dark ? CHyprColor(0xFFFFFFFF) : CHyprColor(0xFF1F2328);

    m_titleTexture = g_pHyprRenderer->renderText(title, foreground, fontSize, false, *FALLBACK_FONT, maxWidth, 400);
    m_buttonTextures = {
        g_pHyprRenderer->renderText("-", foreground, fontSize, false, *FALLBACK_FONT, buttonWidth, 400),
        g_pHyprRenderer->renderText("□", foreground, fontSize, false, *FALLBACK_FONT, buttonWidth, 400),
        g_pHyprRenderer->renderText("×", foreground, fontSize, false, *FALLBACK_FONT, buttonWidth, 400),
    };

    m_cachedTitle     = title;
    m_cachedScale     = scale;
    m_cachedTitleWidth = titleWidth;
    m_cachedDark      = dark;
}

bool CHyprServerTitlebarDecoration::onButton(const Vector2D& coordinates, const IPointer::SButtonEvent& event) {
    if (event.button != 272 || event.state != WL_POINTER_BUTTON_STATE_PRESSED)
        return true;

    const auto window = m_window.lock();
    if (!window)
        return true;

    const auto box = assignedBoxGlobal(window->presentation().renderPresentation());
    const double x = coordinates.x - box.x;
    if (x >= box.w - BUTTON_WIDTH) {
        window->sendClose();
        return true;
    }
    if (x >= box.w - BUTTON_WIDTH * 2.0) {
        const auto mode = Fullscreen::controller()->getFullscreenModes(window).client;
        Fullscreen::controller()->setFullscreenMode(window, std::nullopt, mode == Fullscreen::FSMODE_MAXIMIZED ? Fullscreen::FSMODE_NONE : Fullscreen::FSMODE_MAXIMIZED);
        return true;
    }
    if (x >= box.w - BUTTON_WIDTH * 3.0) {
        Config::Actions::moveToWorkspace("special:minimized", true, window);
        return true;
    }

    if (!Desktop::focusState()->isWindowActive(window))
        Desktop::focusState()->rawWindowFocus(window, Desktop::FOCUS_REASON_CLICK_DOWN);
    return true;
}
