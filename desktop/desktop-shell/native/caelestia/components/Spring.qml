import QtQuick
import qs.services

// Follows target like a damped spring and keeps its speed when the target moves again.
// Qt's SpringAnimation updates at most 62 times a second, which shows on faster displays.
// The defaults suit a highlight that glides between rows.
FrameAnimation {
    id: root

    property real target
    property real value
    property real velocity
    property real stiffness: 520
    property real damping: 38
    property real mass: 1
    // How close counts as arrived.
    property real precision: 0.1
    // Off, value jumps to the target.
    property bool animated: true
    property bool ready: false

    function jump(): void {
        running = false;
        velocity = 0;
        value = target;
    }

    running: false
    onTargetChanged: {
        if (ready && animated && !Motion.reduced)
            running = true;
        else
            jump();
    }
    Component.onCompleted: {
        jump();
        ready = true;
    }
    onTriggered: {
        const dt = Math.min(0.05, frameTime);
        const omega = Math.sqrt(stiffness / mass);
        const decay = Math.min(0.999 * omega, damping / (2 * mass));
        const ring = Math.sqrt(omega * omega - decay * decay);
        const offset = value - target;
        const fade = Math.exp(-decay * dt);
        const sin = Math.sin(ring * dt);
        const cos = Math.cos(ring * dt);
        value = target + fade * (offset * cos + (velocity + decay * offset) / ring * sin);
        velocity = fade * (velocity * cos - (decay * velocity + omega * omega * offset) / ring * sin);
        if (Math.abs(value - target) < precision && Math.abs(velocity) < precision * omega)
            jump();
    }
}
