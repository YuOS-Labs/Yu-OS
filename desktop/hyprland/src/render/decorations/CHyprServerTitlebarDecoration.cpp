#include "CHyprServerTitlebarDecoration.hpp"

#include "../../Compositor.hpp"
#include "../../config/ConfigValue.hpp"
#include "../../desktop/state/FocusState.hpp"
#include "../../desktop/view/window/Window.hpp"
#include "../../desktop/view/window/WindowPresentation.hpp"
#include "../../event/EventBus.hpp"
#include "../../layout/LayoutManager.hpp"
#include "../../layout/supplementary/DragController.hpp"
#include "../../managers/fullscreen/FullscreenController.hpp"
#include "../Renderer.hpp"
#include "../WindowRenderPresentation.hpp"
#include "../pass/RectPassElement.hpp"
#include "../pass/TexPassElement.hpp"

#include <algorithm>
#include <cairo/cairo.h>
#include <cmath>
#include <utility>

using namespace Render;
using namespace Desktop::View;

// Windows 11 caption button metrics, in logical pixels.
static constexpr double BUTTON_WIDTH = 46.0;
static constexpr double GLYPH_SIZE   = 10.0;
static constexpr uint32_t DOUBLE_CLICK_INTERVAL_MS   = 500;
static constexpr double   DOUBLE_CLICK_DISTANCE      = 5.0;

enum eGlyph : uint8_t {
    GLYPH_MINIMIZE,
    GLYPH_MAXIMIZE,
    GLYPH_RESTORE,
    GLYPH_CLOSE,
};

static SP<ITexture> renderGlyph(eGlyph glyph, double scale, const CHyprColor& color) {
    const double size   = std::round(GLYPH_SIZE * scale);
    const double stroke = std::max(1.0, std::floor(scale + 0.25));
    const double half   = stroke / 2.0;
    const double o      = stroke;
    const int    px     = sc<int>(size + 2 * stroke);

    const auto   surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, px, px);
    const auto   cr      = cairo_create(surface);
    cairo_set_source_rgba(cr, color.r, color.g, color.b, color.a);
    cairo_set_line_width(cr, stroke);

    switch (glyph) {
        case GLYPH_MINIMIZE: {
            const double y = o + std::floor(size / 2.0) + half;
            cairo_move_to(cr, o, y);
            cairo_line_to(cr, o + size, y);
            break;
        }
        case GLYPH_MAXIMIZE: cairo_rectangle(cr, o + half, o + half, size - stroke, size - stroke); break;
        case GLYPH_RESTORE: {
            const double front = std::round(size * 0.8);
            const double shift = size - front;
            cairo_rectangle(cr, o + half, o + shift + half, front - stroke, front - stroke);
            cairo_move_to(cr, o + shift + half, o + shift);
            cairo_line_to(cr, o + shift + half, o + half);
            cairo_line_to(cr, o + size - half, o + half);
            cairo_line_to(cr, o + size - half, o + front - half);
            cairo_line_to(cr, o + front, o + front - half);
            break;
        }
        case GLYPH_CLOSE:
            cairo_move_to(cr, o, o);
            cairo_line_to(cr, o + size, o + size);
            cairo_move_to(cr, o + size, o);
            cairo_line_to(cr, o, o + size);
            break;
    }

    cairo_stroke(cr);
    cairo_surface_flush(surface);
    auto tex = g_pHyprRenderer->createTexture(surface);
    cairo_destroy(cr);
    cairo_surface_destroy(surface);
    return tex;
}

static bool isMaximized(PHLWINDOW window) {
    return Fullscreen::controller()->getFullscreenModes(window).client == Fullscreen::FSMODE_MAXIMIZED;
}

CHyprServerTitlebarDecoration::CHyprServerTitlebarDecoration(PHLWINDOW window) : IHyprWindowDecoration(window), m_window(window) {
    m_mouseMove = Event::bus()->m_events.input.mouse.move.listen([this](Vector2D pos, Event::SCallbackInfo&) {
        if (m_hasLastClick && pos.distance(m_lastClickPosition) > DOUBLE_CLICK_DISTANCE)
            m_hasLastClick = false;

        if (m_pendingMove && pos.distance(m_pendingMovePosition) > DOUBLE_CLICK_DISTANCE) {
            m_pendingMove = false;
            m_hasLastClick = false;

            if (const auto window = m_window.lock(); window && !Fullscreen::controller()->isFullscreen(window))
                g_layoutManager->dragController()->dragBegin(window->layoutTarget(), MBIND_MOVE);
        }

        const int hovered = buttonAt(pos);
        if (hovered == m_hoveredButton)
            return;

        m_hoveredButton = hovered;
        damageEntire();
    });
    m_mouseButton = Event::bus()->m_events.input.mouse.button.listen([this](IPointer::SButtonEvent event, Event::SCallbackInfo&) {
        if (event.button == 272 && event.state == WL_POINTER_BUTTON_STATE_RELEASED)
            m_pendingMove = false;
    });
}

SDecorationPositioningInfo CHyprServerTitlebarDecoration::getPositioningInfo() {
    SDecorationPositioningInfo info;
    info.policy   = DECORATION_POSITION_STICKY;
    info.edges    = DECORATION_EDGE_TOP;
    info.priority = 100;
    info.reserved = true;

    const auto window = m_window.lock();
    if (window && !Fullscreen::controller()->isPresentedFullscreen(window, Fullscreen::FSMODE_FULLSCREEN))
        info.desiredExtents = {Vector2D{0.0, HEIGHT}, Vector2D{0.0, 0.0}};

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

    const double scale  = monitor->m_scale;
    const bool   active = Desktop::focusState()->isWindowActive(window);
    static auto  DARK   = CConfigValue<Config::BOOL>("decoration:titlebar_dark");
    const bool   dark   = *DARK;
    const int    round  = sc<int>(window->presentation().rounding() * scale);

    const auto   rect = [&](const CBox& area, CHyprColor color) {
        // Only corners shared with the window are rounded: extend the shape past the clip on every other side.
        const bool atLeft  = area.x <= box.x;
        const bool atRight = area.x + area.w >= box.x + box.w;
        CBox       shape   = area;
        if (atLeft || atRight) {
            shape.h += round;
            if (!atLeft) {
                shape.x -= round;
                shape.w += round;
            }
            if (!atRight)
                shape.w += round;
        }

        CRectPassElement::SRectData data;
        data.box                   = shape;
        data.clipBox               = area;
        data.color                 = color;
        data.color.a *= alpha;
        data.round                 = atLeft || atRight ? round : 0;
        data.roundingPower         = window->presentation().roundingPower();
        data.workspacePresentation = presentation;
        g_pHyprRenderer->addPassElement(ctx, makeUnique<CRectPassElement>(data));
    };

    rect(box, dark ? CHyprColor(active ? 0xFF202020 : 0xFF2B2B2B) : CHyprColor(active ? 0xFFF3F3F3 : 0xFFF9F9F9));

    const double titleWidth = std::max(1.0, m_assignedBox.w - BUTTON_WIDTH * m_buttonTextures.size() - 24.0);
    refreshTextures(scale, titleWidth, dark, isMaximized(window));

    const float contentAlpha = alpha * (active ? 1.0F : 0.5F);

    if (m_titleTexture && m_titleTexture->ok()) {
        CTexPassElement::SRenderData title;
        title.tex                   = m_titleTexture;
        title.box                   = {std::round(box.x + 12.0 * scale), std::round(box.y + (box.h - m_titleTexture->m_size.y) / 2.0), m_titleTexture->m_size.x,
                                       m_titleTexture->m_size.y};
        title.a                     = contentAlpha;
        title.workspacePresentation = presentation;
        g_pHyprRenderer->addPassElement(ctx, makeUnique<CTexPassElement>(std::move(title)));
    }

    const double buttonWidth = std::round(BUTTON_WIDTH * scale);
    for (size_t i = 0; i < m_buttonTextures.size(); ++i) {
        const bool   isClose = i == m_buttonTextures.size() - 1;
        const bool   hovered = sc<int>(i) == m_hoveredButton;
        const CBox   button  = {box.x + box.w - buttonWidth * (m_buttonTextures.size() - i), box.y, buttonWidth, box.h};

        if (hovered)
            rect(button, isClose ? CHyprColor(0xFFC42B1C) : CHyprColor(dark ? 0x15FFFFFF : 0x12000000));

        const auto& texture = hovered && isClose ? m_closeHoverTexture : m_buttonTextures[i];
        if (!texture || !texture->ok())
            continue;

        CTexPassElement::SRenderData icon;
        icon.tex                   = texture;
        icon.box                   = {std::round(button.x + (button.w - texture->m_size.x) / 2.0), std::round(button.y + (button.h - texture->m_size.y) / 2.0),
                                      texture->m_size.x, texture->m_size.y};
        icon.a                     = hovered ? alpha : contentAlpha;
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

    if (buttonAt(coordinates) >= 0)
        return true;

    m_hasLastClick = false;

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

int CHyprServerTitlebarDecoration::buttonAt(const Vector2D& coordinates) const {
    const auto window = m_window.lock();
    if (!window)
        return -1;

    const auto box = assignedBoxGlobal(window->presentation().renderPresentation());
    if (!box.containsPoint(coordinates))
        return -1;

    const int fromRight = sc<int>((box.x + box.w - coordinates.x) / BUTTON_WIDTH);
    const int index     = sc<int>(m_buttonTextures.size()) - 1 - fromRight;
    return index >= 0 ? index : -1;
}

void CHyprServerTitlebarDecoration::refreshTextures(double scale, double titleWidth, bool dark, bool maximized) {
    const auto window = m_window.lock();
    if (!window)
        return;

    const auto& title = window->metadata().title();
    if (m_cachedTitle == title && m_cachedScale == scale && m_cachedTitleWidth == titleWidth && m_cachedDark == dark && m_cachedMaximized == maximized)
        return;

    static auto FALLBACK_FONT = CConfigValue<std::string>("misc:font_family");
    const auto  fontSize      = std::max(1, sc<int>(12.0 * scale));
    const auto  maxWidth      = std::max(1, sc<int>(titleWidth * scale));
    const auto  foreground    = dark ? CHyprColor(0xFFFFFFFF) : CHyprColor(0xFF1A1A1A);

    m_titleTexture   = g_pHyprRenderer->renderText(title, foreground, fontSize, false, *FALLBACK_FONT, maxWidth, 400);
    m_buttonTextures = {
        renderGlyph(GLYPH_MINIMIZE, scale, foreground),
        renderGlyph(maximized ? GLYPH_RESTORE : GLYPH_MAXIMIZE, scale, foreground),
        renderGlyph(GLYPH_CLOSE, scale, foreground),
    };
    m_closeHoverTexture = renderGlyph(GLYPH_CLOSE, scale, CHyprColor(0xFFFFFFFF));

    m_cachedTitle      = title;
    m_cachedScale      = scale;
    m_cachedTitleWidth = titleWidth;
    m_cachedDark       = dark;
    m_cachedMaximized  = maximized;
}

bool CHyprServerTitlebarDecoration::onButton(const Vector2D& coordinates, const IPointer::SButtonEvent& event) {
    if (event.button != 272 || event.state != WL_POINTER_BUTTON_STATE_PRESSED)
        return true;

    const auto window = m_window.lock();
    if (!window)
        return true;

    const int button = buttonAt(coordinates);
    if (button >= 0)
        m_hasLastClick = false;

    switch (button) {
        case 2: window->sendClose(); return true;
        case 1:
            Fullscreen::controller()->setFullscreenMode(window, std::nullopt, isMaximized(window) ? Fullscreen::FSMODE_NONE : Fullscreen::FSMODE_MAXIMIZED);
            return true;
        case 0: Event::bus()->m_events.window.minimize.emit(window, true); return true;
        default: break;
    }

    if (!event.agent && !Desktop::focusState()->isWindowActive(window))
        Desktop::focusState()->rawWindowFocus(window, Desktop::FOCUS_REASON_CLICK_DOWN);

    const auto box = assignedBoxGlobal(window->presentation().renderPresentation());
    if (!box.containsPoint(coordinates))
        return true;

    if (m_hasLastClick && event.timeMs - m_lastClickTimeMs <= DOUBLE_CLICK_INTERVAL_MS &&
        coordinates.distance(m_lastClickPosition) <= DOUBLE_CLICK_DISTANCE) {
        m_hasLastClick = false;
        Fullscreen::controller()->setFullscreenMode(window, std::nullopt, isMaximized(window) ? Fullscreen::FSMODE_NONE : Fullscreen::FSMODE_MAXIMIZED);
        return true;
    }

    m_lastClickTimeMs = event.timeMs;
    m_lastClickPosition = coordinates;
    m_hasLastClick = true;
    m_pendingMove = !event.agent && !Fullscreen::controller()->isFullscreen(window);
    m_pendingMovePosition = coordinates;

    return true;
}
