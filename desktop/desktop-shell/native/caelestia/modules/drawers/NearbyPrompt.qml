import QtQuick
import QtQuick.Layouts
import Caelestia.I18n
import qs.components
import qs.components.containers
import qs.services

// AirDrop takes the Wi-Fi radio for itself on this computer, so it asks first.
Prompt {
    name: "yuos-nearby-prompt"
    shown: Quiet.nearbyConfirmPending
    dims: true
    cardWidth: 320
    picture: "data:image/svg+xml;utf8," + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 56 56"><defs><linearGradient id="g" x2="0" y2="1"><stop stop-color="#4b8eff"/><stop offset="1" stop-color="#005cfe"/></linearGradient></defs><rect width="56" height="56" rx="14" fill="url(#g)"/><path transform="translate(14 14) scale(1.75)" d="M3.1 11.6 A6 6 0 1 1 12.9 11.6 M4.9 10.4 A3.8 3.8 0 1 1 11.1 10.4 M6.7 9.1 A1.6 1.6 0 1 1 9.3 9.1 M8 12.5 H8.1" fill="none" stroke="#fff" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>')
    title: Quiet.nearbyConfirmReceive ? Tr.tr("Pause Wi-Fi to receive files?") : Tr.tr("Pause Wi-Fi to send files?")
    message: Tr.tr("Internet access will be temporarily unavailable during AirDrop transfer. Wi-Fi reconnects automatically when finished or stopped.")
    onAccepted: Quiet.confirmNearbyStart()
    onRejected: Quiet.cancelNearbyStart()

    RowLayout {
        Layout.fillWidth: true
        spacing: 8

        PromptButton {
            Layout.preferredWidth: 1
            label: Tr.tr("Cancel")
            onClicked: Quiet.cancelNearbyStart()
        }
        PromptButton {
            Layout.preferredWidth: 1
            label: Tr.tr("Continue")
            primary: true
            onClicked: Quiet.confirmNearbyStart()
        }
    }
}
