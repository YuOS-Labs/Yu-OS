#pragma once

#include <cstdint>
#include <wayland-server-protocol.h>
#include "../helpers/signal/Signal.hpp"
#include "../helpers/math/Math.hpp"
#include "../helpers/time/Time.hpp"
#include "../protocols/types/DataDevice.hpp"
#include "../devices/IKeyboard.hpp"
#include <vector>

constexpr size_t MAX_SERIAL_STORE_LEN = 100;

class CWLSurfaceResource;
class CWLSeatResource;
class CWLKeyboardResource;
class IPointer;

class IKeyboardEventHandler {
  public:
    virtual ~IKeyboardEventHandler() = default;

    virtual void onKeyboardKey(const IKeyboard::SKeyEvent& event, SP<IKeyboard> keyboard) = 0;
};

class CKeyboardEventHandlerStack {
  public:
    void push(WP<IKeyboardEventHandler> handler);
    bool remove(WP<IKeyboardEventHandler> handler);

    bool dispatch(const IKeyboard::SKeyEvent& event, SP<IKeyboard> keyboard, bool allowNewPress);
    void onKeyboardRemoved(SP<IKeyboard> keyboard);

  private:
    struct SOwnedKey {
        WP<IKeyboard>             keyboard;
        uint32_t                  keycode = 0;
        WP<IKeyboardEventHandler> handler;
    };

    void                                   pruneHandlers();

    std::vector<WP<IKeyboardEventHandler>> m_handlers;
    std::vector<SOwnedKey>                 m_ownedKeys;
};

/*
    A seat grab defines a restricted set of surfaces that can be focused.
    Only one grab can be active at a time

    when a grab is removed, refocus() will happen

    Different from a constraint.

    When first set with setGrab, SeatManager will try to find a surface that is at the mouse pointer to focus,
    from first added to last added. If none are, first is focused.
*/
class CSeatGrab {
  public:
    bool accepts(SP<CWLSurfaceResource> surf);
    void add(SP<CWLSurfaceResource> surf);
    void remove(SP<CWLSurfaceResource> surf);
    void setCallback(std::function<void()> onEnd_);
    void clear();

    bool m_keyboard = false;
    bool m_pointer  = false;

  private:
    std::vector<WP<CWLSurfaceResource>> m_surfs;
    std::function<void()>               m_onEnd;
    friend class CSeatManager;
};

class CSeatManager {
  public:
    CSeatManager();

    void                       updateCapabilities(uint32_t capabilities); // in IHID caps

    void                       setMouse(SP<IPointer> mouse);
    void                       setKeyboard(SP<IKeyboard> keeb);
    void                       updateActiveKeyboardData(); // updates the clients with the keymap and repeat info

    void                       setKeyboardFocus(SP<CWLSurfaceResource> surf);
    void                       sendKeyboardKey(uint32_t timeMs, uint32_t key, wl_keyboard_key_state state);
    void                       sendKeyboardMods(uint32_t depressed, uint32_t latched, uint32_t locked, uint32_t group);

    // The Agent's keyboard for a window behind the lock screen, whose own keyboard never leaves it.
    void                       setAgentKeyboardFocus(SP<CWLSurfaceResource> surf);
    void                       sendAgentKey(uint32_t timeMs, uint32_t key, uint32_t mods, uint32_t locked, uint32_t group);
    // Whether the user or the Agent types in this client.
    bool                       hasKeyboard(wl_client* client) const;

    CKeyboardEventHandlerStack m_keyboardEventHandlers;

    void                       setPointerFocus(SP<CWLSurfaceResource> surf, const Vector2D& local);
    void                       sendPointerMotion(uint32_t timeMs, const Vector2D& local);
    void                       sendPointerButton(uint32_t timeMs, uint32_t key, wl_pointer_button_state state);
    void                       sendPointerFrame();
    void                       sendPointerFrame(WP<CWLSeatResource> pResource);

    // The Agent's own mice. Each drives the wl_pointer of the client below it with the same events as the
    // physical mouse, whose position, focus and keyboard focus stay untouched. A null surface leaves the client.
    void                       agentPointerMotion(uint32_t id, SP<CWLSurfaceResource> surf, const Vector2D& local, uint32_t timeMs);
    bool                       agentPointerButton(uint32_t id, uint32_t timeMs, uint32_t button, wl_pointer_button_state state);
    bool                       agentPointerAxis(uint32_t id, uint32_t timeMs, wl_pointer_axis axis, double value, int32_t value120);
    // While busy, a mouse keeps its client to itself. At rest it makes way for the physical one.
    void                       setAgentPointerBusy(uint32_t id, bool busy);
    void                       removeAgentPointer(uint32_t id);
    bool                       agentPointerBusyIn(wl_client* client) const;
    bool                       isAgentSerial(uint32_t serial) const;
    // The Agent just pressed in this client, so what the client opens now belongs to the Agent.
    bool                       agentPressedIn(wl_client* client) const;
    void                       sendPointerAxis(uint32_t timeMs, wl_pointer_axis axis, double value, int32_t discrete, int32_t value120, wl_pointer_axis_source source,
                                               wl_pointer_axis_relative_direction relative);

    void                       sendTouchDown(SP<CWLSurfaceResource> surf, uint32_t timeMs, int32_t id, const Vector2D& local);
    void                       sendTouchUp(uint32_t timeMs, int32_t id);
    void                       sendTouchMotion(uint32_t timeMs, int32_t id, const Vector2D& local);
    void                       sendTouchFrame();
    void                       sendTouchCancel();
    void                       sendTouchShape(int32_t id, const Vector2D& shape);
    void                       sendTouchOrientation(int32_t id, double angle);

    void                       resendEnterEvents();

    uint32_t                   nextSerial(SP<CWLSeatResource> seatResource, bool enter = false);
    // pops the serial if it was valid, meaning it is consumed.
    bool                serialValid(SP<CWLSeatResource> seatResource, uint32_t serial, bool erase = true);
    void                recordPointerButtonSerial(SP<CWLSeatResource> seatResource, uint32_t serial, SP<CWLSurfaceResource> surface, uint32_t button);
    void                clearPointerButtonSerials(SP<CWLSeatResource> seatResource, SP<CWLSurfaceResource> surface, uint32_t button);
    bool                pointerButtonSerialValid(SP<CWLSeatResource> seatResource, uint32_t serial, SP<CWLSurfaceResource> surface, bool erase = true);

    void                onSetCursor(SP<CWLSeatResource> seatResource, uint32_t serial, SP<CWLSurfaceResource> surf, const Vector2D& hotspot);

    SP<CWLSeatResource> seatResourceForClient(wl_client* client);

    struct {
        WP<CWLSurfaceResource> keyboardFocus;
        WP<CWLSeatResource>    keyboardFocusResource;

        WP<CWLSurfaceResource> pointerFocus;
        WP<CWLSeatResource>    pointerFocusResource;

        WP<CWLSurfaceResource> touchFocus;
        WP<CWLSeatResource>    touchFocusResource;

        WP<CWLSurfaceResource> dndPointerFocus;
    } m_state;

    // A client asked to move (no edges) or resize its window with the Agent's mouse.
    struct SAgentWindowDrag {
        WP<CWLSurfaceResource> surface;
        uint32_t               edges = 0;
    };

    struct SSetCursorEvent {
        SP<CWLSurfaceResource> surf = nullptr;
        Vector2D               hotspot;
    };

    struct {
        CSignalT<>                keyboardFocusChange;
        CSignalT<>                pointerFocusChange;
        CSignalT<>                dndPointerFocusChange;
        CSignalT<>                touchFocusChange;
        CSignalT<SSetCursorEvent> setCursor;
        CSignalT<SAgentWindowDrag> agentWindowDrag;
        CSignalT<>                setSelection;
        CSignalT<>                setPrimarySelection;
    } m_events;

    struct {
        WP<IDataSource>     currentSelection;
        CHyprSignalListener destroySelection;
        WP<IDataSource>     currentPrimarySelection;
        CHyprSignalListener destroyPrimarySelection;
    } m_selection;

    void setCurrentSelection(SP<IDataSource> source);
    void setCurrentPrimarySelection(SP<IDataSource> source);

    // do not write to directly, use set...
    WP<IPointer>  m_mouse;
    WP<IKeyboard> m_keyboard;

    void          setGrab(SP<CSeatGrab> grab); // nullptr removes
    SP<CSeatGrab> m_seatGrab;

  private:
    struct SPointerButtonSerial {
        uint32_t               serial = 0;
        uint32_t               button = 0;
        WP<CWLSurfaceResource> surface;
    };

    struct SSeatResourceContainer {
        SSeatResourceContainer(SP<CWLSeatResource>);

        WP<CWLSeatResource>               resource;
        uint32_t                          enterSerial = 0; // remember this forever
        std::vector<uint32_t>             serials;         // old -> new
        std::vector<SPointerButtonSerial> pointerButtonSerials;

        struct {
            CHyprSignalListener destroy;
        } listeners;
    };

    std::vector<SP<SSeatResourceContainer>> m_seatResources;
    void                                    onNewSeatResource(SP<CWLSeatResource> resource);
    SP<SSeatResourceContainer>              containerForResource(SP<CWLSeatResource> seatResource);

    void                                    refocusGrab();

    struct SAgentPointer {
        uint32_t               id     = 0;
        wl_client*             client = nullptr;
        WP<CWLSurfaceResource> surface;
        bool                   busy = false;
    };

    std::vector<SAgentPointer> m_agentPointers;
    std::vector<uint32_t>      m_agentSerials;
    wl_client*                 m_agentPressClient = nullptr;
    Time::steady_tp            m_agentPressTime;

    WP<CWLSurfaceResource>     m_agentKeyboardFocus;
    void                       forAgentKeyboards(const std::function<void(CWLKeyboardResource&)>& fn);

    SAgentPointer&             agentPointer(uint32_t id);
    // Leaves the client and gives it back to the physical pointer when that one is there.
    void                       rememberAgentSerial(uint32_t serial);
    void                       leaveAgentClient(SAgentPointer& pointer);
    void                       leaveAgentClients(wl_client* client);

    struct {
        CHyprSignalListener newSeatResource;
        CHyprSignalListener keyboardSurfaceDestroy;
        CHyprSignalListener pointerSurfaceDestroy;
        CHyprSignalListener touchSurfaceDestroy;
    } m_listeners;

    Vector2D m_lastLocalCoords;
    int      m_touchLocks = 0; // we assume there aint like 20 touch devices at once...

    friend struct SSeatResourceContainer;
    friend class CSeatGrab;
};

inline UP<CSeatManager> g_pSeatManager;
