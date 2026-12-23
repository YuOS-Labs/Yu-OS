#pragma once

#include "IHyprWindowDecoration.hpp"
#include "../Texture.hpp"
#include "../../devices/IPointer.hpp"
#include "../../helpers/signal/Signal.hpp"
#include <array>
#include <cstdint>
#include <string>

namespace Desktop::View {
    class CWindow;
}

class CHyprServerTitlebarDecoration : public IHyprWindowDecoration {
  public:
    static constexpr double HEIGHT = 32.0;

    CHyprServerTitlebarDecoration(PHLWINDOW window);

    SDecorationPositioningInfo getPositioningInfo() override;
    void                       onPositioningReply(const SDecorationPositioningReply& reply) override;
    void                       draw(Render::CRenderContext& ctx, PHLMONITOR monitor, float const& alpha, const Render::SWindowRenderPresentation& presentation) override;
    eDecorationType            getDecorationType() override;
    void                       updateWindow(PHLWINDOW window) override;
    void                       damageEntire() override;
    bool                       onInputOnDeco(eInputType type, const Vector2D& coordinates, std::any data = {}) override;
    eDecorationLayer           getDecorationLayer() override;
    uint64_t                   getDecorationFlags() override;
    void                       onWindowFocus() override;

  private:
    CBox             assignedBoxGlobal(const Render::SWindowRenderPresentation& presentation) const;
    void             refreshTextures(double scale, double titleWidth, bool dark, bool maximized);
    bool             onButton(const Vector2D& coordinates, const IPointer::SButtonEvent& event);
    int              buttonAt(const Vector2D& coordinates) const;

    PHLWINDOWREF                  m_window;
    CBox                          m_assignedBox;
    std::string                   m_cachedTitle;
    double                        m_cachedScale      = 0;
    double                        m_cachedTitleWidth = 0;
    bool                          m_cachedDark       = false;
    bool                          m_cachedMaximized  = false;
    int                           m_hoveredButton    = -1;
    uint32_t                      m_lastClickTimeMs   = 0;
    Vector2D                      m_lastClickPosition;
    Vector2D                      m_pendingMovePosition;
    bool                          m_hasLastClick      = false;
    bool                          m_pendingMove       = false;
    CHyprSignalListener           m_mouseMove;
    CHyprSignalListener           m_mouseButton;
    SP<Render::ITexture>          m_titleTexture;
    std::array<SP<Render::ITexture>, 3> m_buttonTextures;
    SP<Render::ITexture>          m_closeHoverTexture;
};
