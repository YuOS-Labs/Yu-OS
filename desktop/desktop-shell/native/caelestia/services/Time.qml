pragma Singleton

import QtQuick
import Quickshell
import Caelestia.I18n

Singleton {
    property alias enabled: clock.enabled
    readonly property date date: clock.date
    readonly property int hours: clock.hours
    readonly property int minutes: clock.minutes
    readonly property int seconds: clock.seconds

    readonly property string timeStr: format(Units.twelveHourClock ? "hh:mm:A" : "hh:mm")
    readonly property list<string> timeComponents: timeStr.split(":")
    readonly property string hourStr: timeComponents[0] ?? ""
    readonly property string minuteStr: timeComponents[1] ?? ""
    readonly property string amPmStr: timeComponents[2] ?? ""

    // The time of day as chosen in Settings; narrow places leave out AM or PM.
    function time(date: date, seconds = false, narrow = false): string {
        const rest = seconds ? "mm:ss" : "mm";
        const text = Tr.formatDateTime(date, Units.twelveHourClock ? `h:${rest} A` : `hh:${rest}`);
        return narrow ? text.split(" ")[0] : text;
    }

    function format(fmt: string): string {
        return Tr.formatDateTime(clock.date, fmt);
    }

    SystemClock {
        id: clock

        precision: SystemClock.Seconds
    }
}
