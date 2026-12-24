pragma Singleton
pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Io
import Caelestia.I18n

// Cities, time zones and the looks a clock widget can take.
Singleton {
    id: root

    readonly property int maxClocks: 4
    readonly property var styles: ["classic", "bold", "track", "ring", "digital", "flip", "dots", "sky"]
    // "auto" follows the card's own text colour.
    readonly property var colors: ["#ff9f0a", "#ff5a4f", "#ff5fa2", "#a66bff", "#5e6bff", "#0a84ff", "#17b3c9", "#2fbf71", "auto"]
    readonly property var backgrounds: [
        { id: "auto" },
        { id: "white", from: "#ffffff", to: "#f1f3f7" },
        { id: "black", from: "#22252e", to: "#0e1015" },
        { id: "peach", from: "#ffe9d6", to: "#ffc7ad" },
        { id: "lilac", from: "#eee6ff", to: "#cbbcfb" },
        { id: "mint", from: "#d8f7e6", to: "#94dfc4" },
        { id: "ocean", from: "#4aa8ff", to: "#1f56d8" },
        { id: "dusk", from: "#ff9068", to: "#a0418f" },
        { id: "aurora", from: "#2b3a8f", to: "#0f7f78" }
    ]
    readonly property var cities: [
        { id: "beijing", zone: "Asia/Shanghai", name: Tr.tr("Beijing") },
        { id: "new_york", zone: "America/New_York", name: Tr.tr("New York") },
        { id: "london", zone: "Europe/London", name: Tr.tr("London") },
        { id: "tokyo", zone: "Asia/Tokyo", name: Tr.tr("Tokyo") },
        { id: "paris", zone: "Europe/Paris", name: Tr.tr("Paris") },
        { id: "los_angeles", zone: "America/Los_Angeles", name: Tr.tr("Los Angeles") },
        { id: "san_francisco", zone: "America/Los_Angeles", name: Tr.tr("San Francisco") },
        { id: "seattle", zone: "America/Los_Angeles", name: Tr.tr("Seattle") },
        { id: "shanghai", zone: "Asia/Shanghai", name: Tr.tr("Shanghai") },
        { id: "shenzhen", zone: "Asia/Shanghai", name: Tr.tr("Shenzhen") },
        { id: "guangzhou", zone: "Asia/Shanghai", name: Tr.tr("Guangzhou") },
        { id: "hangzhou", zone: "Asia/Shanghai", name: Tr.tr("Hangzhou") },
        { id: "chengdu", zone: "Asia/Shanghai", name: Tr.tr("Chengdu") },
        { id: "hong_kong", zone: "Asia/Hong_Kong", name: Tr.tr("Hong Kong") },
        { id: "macau", zone: "Asia/Macau", name: Tr.tr("Macau") },
        { id: "taipei", zone: "Asia/Taipei", name: Tr.tr("Taipei") },
        { id: "singapore", zone: "Asia/Singapore", name: Tr.tr("Singapore") },
        { id: "seoul", zone: "Asia/Seoul", name: Tr.tr("Seoul") },
        { id: "osaka", zone: "Asia/Tokyo", name: Tr.tr("Osaka") },
        { id: "bangkok", zone: "Asia/Bangkok", name: Tr.tr("Bangkok") },
        { id: "kuala_lumpur", zone: "Asia/Kuala_Lumpur", name: Tr.tr("Kuala Lumpur") },
        { id: "jakarta", zone: "Asia/Jakarta", name: Tr.tr("Jakarta") },
        { id: "manila", zone: "Asia/Manila", name: Tr.tr("Manila") },
        { id: "hanoi", zone: "Asia/Ho_Chi_Minh", name: Tr.tr("Hanoi") },
        { id: "ho_chi_minh", zone: "Asia/Ho_Chi_Minh", name: Tr.tr("Ho Chi Minh City") },
        { id: "mumbai", zone: "Asia/Kolkata", name: Tr.tr("Mumbai") },
        { id: "new_delhi", zone: "Asia/Kolkata", name: Tr.tr("New Delhi") },
        { id: "bengaluru", zone: "Asia/Kolkata", name: Tr.tr("Bengaluru") },
        { id: "kathmandu", zone: "Asia/Kathmandu", name: Tr.tr("Kathmandu") },
        { id: "dhaka", zone: "Asia/Dhaka", name: Tr.tr("Dhaka") },
        { id: "karachi", zone: "Asia/Karachi", name: Tr.tr("Karachi") },
        { id: "dubai", zone: "Asia/Dubai", name: Tr.tr("Dubai") },
        { id: "riyadh", zone: "Asia/Riyadh", name: Tr.tr("Riyadh") },
        { id: "doha", zone: "Asia/Qatar", name: Tr.tr("Doha") },
        { id: "tehran", zone: "Asia/Tehran", name: Tr.tr("Tehran") },
        { id: "jerusalem", zone: "Asia/Jerusalem", name: Tr.tr("Jerusalem") },
        { id: "istanbul", zone: "Europe/Istanbul", name: Tr.tr("Istanbul") },
        { id: "moscow", zone: "Europe/Moscow", name: Tr.tr("Moscow") },
        { id: "berlin", zone: "Europe/Berlin", name: Tr.tr("Berlin") },
        { id: "munich", zone: "Europe/Berlin", name: Tr.tr("Munich") },
        { id: "frankfurt", zone: "Europe/Berlin", name: Tr.tr("Frankfurt") },
        { id: "amsterdam", zone: "Europe/Amsterdam", name: Tr.tr("Amsterdam") },
        { id: "brussels", zone: "Europe/Brussels", name: Tr.tr("Brussels") },
        { id: "madrid", zone: "Europe/Madrid", name: Tr.tr("Madrid") },
        { id: "barcelona", zone: "Europe/Madrid", name: Tr.tr("Barcelona") },
        { id: "lisbon", zone: "Europe/Lisbon", name: Tr.tr("Lisbon") },
        { id: "rome", zone: "Europe/Rome", name: Tr.tr("Rome") },
        { id: "milan", zone: "Europe/Rome", name: Tr.tr("Milan") },
        { id: "zurich", zone: "Europe/Zurich", name: Tr.tr("Zurich") },
        { id: "geneva", zone: "Europe/Zurich", name: Tr.tr("Geneva") },
        { id: "vienna", zone: "Europe/Vienna", name: Tr.tr("Vienna") },
        { id: "prague", zone: "Europe/Prague", name: Tr.tr("Prague") },
        { id: "warsaw", zone: "Europe/Warsaw", name: Tr.tr("Warsaw") },
        { id: "budapest", zone: "Europe/Budapest", name: Tr.tr("Budapest") },
        { id: "athens", zone: "Europe/Athens", name: Tr.tr("Athens") },
        { id: "stockholm", zone: "Europe/Stockholm", name: Tr.tr("Stockholm") },
        { id: "copenhagen", zone: "Europe/Copenhagen", name: Tr.tr("Copenhagen") },
        { id: "oslo", zone: "Europe/Oslo", name: Tr.tr("Oslo") },
        { id: "helsinki", zone: "Europe/Helsinki", name: Tr.tr("Helsinki") },
        { id: "dublin", zone: "Europe/Dublin", name: Tr.tr("Dublin") },
        { id: "edinburgh", zone: "Europe/London", name: Tr.tr("Edinburgh") },
        { id: "kyiv", zone: "Europe/Kyiv", name: Tr.tr("Kyiv") },
        { id: "reykjavik", zone: "Atlantic/Reykjavik", name: Tr.tr("Reykjavik") },
        { id: "cairo", zone: "Africa/Cairo", name: Tr.tr("Cairo") },
        { id: "nairobi", zone: "Africa/Nairobi", name: Tr.tr("Nairobi") },
        { id: "lagos", zone: "Africa/Lagos", name: Tr.tr("Lagos") },
        { id: "johannesburg", zone: "Africa/Johannesburg", name: Tr.tr("Johannesburg") },
        { id: "cape_town", zone: "Africa/Johannesburg", name: Tr.tr("Cape Town") },
        { id: "casablanca", zone: "Africa/Casablanca", name: Tr.tr("Casablanca") },
        { id: "washington", zone: "America/New_York", name: Tr.tr("Washington, D.C.") },
        { id: "boston", zone: "America/New_York", name: Tr.tr("Boston") },
        { id: "miami", zone: "America/New_York", name: Tr.tr("Miami") },
        { id: "atlanta", zone: "America/New_York", name: Tr.tr("Atlanta") },
        { id: "chicago", zone: "America/Chicago", name: Tr.tr("Chicago") },
        { id: "houston", zone: "America/Chicago", name: Tr.tr("Houston") },
        { id: "dallas", zone: "America/Chicago", name: Tr.tr("Dallas") },
        { id: "denver", zone: "America/Denver", name: Tr.tr("Denver") },
        { id: "phoenix", zone: "America/Phoenix", name: Tr.tr("Phoenix") },
        { id: "las_vegas", zone: "America/Los_Angeles", name: Tr.tr("Las Vegas") },
        { id: "anchorage", zone: "America/Anchorage", name: Tr.tr("Anchorage") },
        { id: "honolulu", zone: "Pacific/Honolulu", name: Tr.tr("Honolulu") },
        { id: "toronto", zone: "America/Toronto", name: Tr.tr("Toronto") },
        { id: "montreal", zone: "America/Toronto", name: Tr.tr("Montreal") },
        { id: "vancouver", zone: "America/Vancouver", name: Tr.tr("Vancouver") },
        { id: "mexico_city", zone: "America/Mexico_City", name: Tr.tr("Mexico City") },
        { id: "sao_paulo", zone: "America/Sao_Paulo", name: Tr.tr("São Paulo") },
        { id: "buenos_aires", zone: "America/Argentina/Buenos_Aires", name: Tr.tr("Buenos Aires") },
        { id: "santiago", zone: "America/Santiago", name: Tr.tr("Santiago") },
        { id: "bogota", zone: "America/Bogota", name: Tr.tr("Bogotá") },
        { id: "lima", zone: "America/Lima", name: Tr.tr("Lima") },
        { id: "sydney", zone: "Australia/Sydney", name: Tr.tr("Sydney") },
        { id: "melbourne", zone: "Australia/Melbourne", name: Tr.tr("Melbourne") },
        { id: "brisbane", zone: "Australia/Brisbane", name: Tr.tr("Brisbane") },
        { id: "perth", zone: "Australia/Perth", name: Tr.tr("Perth") },
        { id: "auckland", zone: "Pacific/Auckland", name: Tr.tr("Auckland") }
    ]

    property string localZone: ""
    property var offsets: ({})

    // Changes once a minute, so clocks without a second hand stay idle in between.
    readonly property double minute: Math.floor(Time.date.getTime() / 60000) * 60000

    function cityName(id: string): string {
        return id === "local" ? Tr.trCtx("Local", "local time") : cities.find(city => city.id === id)?.name ?? id;
    }

    function matchingCities(query: string): var {
        const wanted = query.trim().toLowerCase();
        return ["local", ...cities.map(city => city.id)].filter(id =>
            cityName(id).toLowerCase().includes(wanted) || id.replace(/_/g, " ").includes(wanted)
        );
    }

    // The clocks a widget entry shows, with everything the user has not chosen filled in.
    function clocksOf(entry: var): var {
        const fallback = entry?.kind === "clock"
            ? ["local"]
            : cities.filter(city => city.zone !== localZone).slice(0, maxClocks).map(city => city.id);
        return (entry?.clocks ?? fallback.map(city => ({ city }))).slice(0, maxClocks).map(clock => ({
            city: clock.city,
            style: clock.style ?? "classic",
            color: clock.color ?? colors[0]
        }));
    }

    function at(cityId: string, now: double): var {
        const here = -new Date(now).getTimezoneOffset();
        const spans = offsets[cities.find(city => city.id === cityId)?.zone] ?? [[null, here]];
        const offset = spans.find(span => span[0] === null || now < span[0])[1];
        const there = new Date(now + offset * 60000);
        const dayOf = minutes => Math.floor((now / 60000 + minutes) / 1440);
        const hour = there.getUTCHours() + there.getUTCMinutes() / 60;
        return {
            hours: there.getUTCHours(),
            minutes: there.getUTCMinutes(),
            hour: hour,
            night: hour < 6 || hour >= 18,
            days: dayOf(offset) - dayOf(here),
            ahead: offset - here
        };
    }

    function hoursText(moment: var): string {
        return `${Units.twelveHourClock ? (moment.hours + 11) % 12 + 1 : moment.hours.toString().padStart(2, "0")}`;
    }

    function minutesText(moment: var): string {
        return moment.minutes.toString().padStart(2, "0");
    }

    function dayText(moment: var): string {
        return moment.days > 0 ? Tr.tr("Tomorrow") : moment.days < 0 ? Tr.tr("Yesterday") : Tr.tr("Today");
    }

    function aheadText(moment: var): string {
        const gap = Math.abs(moment.ahead);
        const hours = Math.floor(gap / 60);
        const text = gap % 60 ? `${hours}:${(gap % 60).toString().padStart(2, "0")}` : `${hours}`;
        return gap ? Tr.trCtx("%1h", "hours ahead or behind").arg((moment.ahead > 0 ? "+" : "−") + text) : "";
    }

    function mix(from: color, to: color, amount: real): color {
        return Qt.rgba(from.r + (to.r - from.r) * amount, from.g + (to.g - from.g) * amount, from.b + (to.b - from.b) * amount, 1);
    }

    // The sky over a city: [top, bottom] at that hour of the day.
    function sky(hour: real): var {
        const stops = [
            [0, "#0b1030", "#1f2858"], [5, "#141a45", "#45407f"], [6.5, "#4d5cab", "#f0a184"], [8, "#4796ea", "#9ccff8"],
            [12, "#2f7fe6", "#7dbdf8"], [16.8, "#3a78d2", "#86b7ea"], [17.6, "#5a6cc0", "#f3ae83"], [18.4, "#5b4b9e", "#f58a69"], [20, "#1c2156", "#4f3d80"], [24, "#0b1030", "#1f2858"]
        ];
        const next = stops.findIndex(stop => stop[0] > hour);
        const [from, to] = [stops[next - 1], stops[next]];
        const amount = (hour - from[0]) / (to[0] - from[0]);
        return [mix(from[1], to[1], amount), mix(from[2], to[2], amount)];
    }

    // A card background as two colours; null leaves the theme's own card.
    function backgroundOf(value: string): var {
        if (!value || value === "auto")
            return null;
        return backgrounds.find(item => item.id === value)
            ?? { from: Qt.lighter(value, 1.12), to: Qt.darker(value, 1.12) };
    }

    function inkOn(fill: color): color {
        return 0.299 * fill.r + 0.587 * fill.g + 0.114 * fill.b > 0.66 ? "#19202b" : "#ffffff";
    }

    Process {
        command: ["/usr/bin/python3", Quickshell.shellPath("utils/scripts/world_zones.py"), ...new Set(root.cities.map(city => city.zone))]
        running: true
        stdout: StdioCollector {
            onStreamFinished: {
                const reply = JSON.parse(text);
                root.offsets = reply.zones;
                root.localZone = reply.local;
            }
        }
    }
}
