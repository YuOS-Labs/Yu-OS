#pragma once

#include "IHyprWindowDecoration.hpp"
#include "../Texture.hpp"
#include "../../devices/IPointer.hpp"
#include <array>
#include <string>

namespace Desktop::View {
    class CWindow;
}

class CHyprServerTitlebarDecoration : public IHyprWindowDecoration {
  public:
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
    void             refreshTextures(double scale, double titleWidth, bool dark);
    bool             onButton(const Vector2D& coordinates, const IPointer::SButtonEvent& event);

    PHLWINDOWREF                  m_window;
    CBox                          m_assignedBox;
    std::string                   m_cachedTitle;
    double                        m_cachedScale      = 0;
    double                        m_cachedTitleWidth = 0;
    bool                          m_cachedDark       = false;
    SP<Render::ITexture> m_titleTexture;
    std::array<SP<Render::ITexture>, 3> m_buttonTextures;
};
