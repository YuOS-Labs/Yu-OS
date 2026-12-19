pragma ComponentBehavior: Bound

import QtQuick
import Quickshell

// Pixel avatar for the Yu Agent. Sprites come from assets/agent-avatars.json;
// the same frame rules are implemented by the native Agent UI (avatar.rs).
// Each cell is a whole number of physical pixels so the art stays crisp at
// fractional scales; the grid is centred inside the item.
Canvas {
    id: avatar

    required property var sprite
    property string outline: "#1E1B2E"
    property string mouthOpen: "#9F1239"
    property string phase: "idle"
    property real seed: 0

    property var layers: ({ body: [], eyes: [], mouth: [], mouthOpen: [], parts: [] })
    property real t: 0
    readonly property real dpr: (QsWindow.window as QsWindow)?.devicePixelRatio ?? 1

    antialiasing: false
    smooth: false
    onDprChanged: requestPaint()
    onSpriteChanged: build()
    onTChanged: requestPaint()
    onWidthChanged: requestPaint()
    onHeightChanged: requestPaint()
    Component.onCompleted: build()

    Timer {
        interval: 55
        repeat: true
        running: avatar.visible && !!avatar.sprite
        onTriggered: avatar.t = Date.now() / 1000 + avatar.seed
    }

    function build(): void {
        const s = sprite;
        if (!s || !s.rows) {
            layers = { body: [], eyes: [], mouth: [], mouthOpen: [], parts: [] };
            return;
        }
        const rows = s.rows;
        const filled = (x, y) => y >= 0 && y < 16 && x >= 0 && x < 16 && rows[y][x] !== ".";
        const entry = ch => s.palette[ch] || { color: "#000000" };
        const group = (x, y) => {
            const m = entry(rows[y][x]).motion;
            return m ? `${m} ${x < 8 ? "L" : "R"}` : "body";
        };
        const groups = { body: { line: [], fill: [] } };
        const add = (g, k, cell) => {
            if (!groups[g])
                groups[g] = { line: [], fill: [] };
            groups[g][k].push(cell);
        };
        const eyes = [], mouth = [], open = [];
        const near = (x, y) => [[x - 1, y], [x + 1, y], [x, y - 1], [x, y + 1]].filter(p => filled(p[0], p[1]));
        for (let y = -1; y <= 16; y++) {
            for (let x = -1; x <= 16; x++) {
                if (filled(x, y)) {
                    const ch = rows[y][x];
                    const g = group(x, y);
                    const color = entry(ch).color;
                    if (ch === "e") {
                        eyes.push([x, y, color]);
                    } else if (ch === "m") {
                        mouth.push([x, y, color]);
                        open.push([x, y, mouthOpen]);
                        if (filled(x, y + 1) && rows[y + 1][x] !== "m")
                            open.push([x, y + 1, mouthOpen]);
                    } else {
                        add(g, "fill", [x, y, color]);
                    }
                    if (g !== "body" && near(x, y).some(p => group(p[0], p[1]) === "body"))
                        add("body", "line", [x, y, outline]);
                } else {
                    const seen = {};
                    for (const p of near(x, y)) {
                        const g = group(p[0], p[1]);
                        if (!seen[g]) {
                            seen[g] = true;
                            add(g, "line", [x, y, outline]);
                        }
                    }
                }
            }
        }
        const parts = [];
        for (const key in groups) {
            if (key === "body")
                continue;
            const [motion, side] = key.split(" ");
            parts.push({ motion, side, cells: groups[key].line.concat(groups[key].fill) });
        }
        layers = {
            body: groups.body.line.concat(groups.body.fill),
            eyes,
            mouth,
            mouthOpen: open,
            parts
        };
        requestPaint();
    }

    function frac(v: real): real {
        return v - Math.floor(v);
    }

    // Offset of a moving part in cells for the current frame.
    function partOffset(motion: string, side: string): var {
        const sideways = motion === "petal" || motion === "wiggle" || motion === "swing" || motion === "swivel";
        const move = sideways ? [side === "L" ? -1 : 1, 0] : [0, -1];
        const alternate = side === "R" && (motion === "ear" || motion === "leaf" || motion === "wiggle" || motion === "swing")
            || motion === "tail";
        let on = false;
        if (phase === "speaking" || phase === "listening") {
            const cycle = phase === "speaking" ? 0.44 : 0.8;
            on = frac((t + (alternate ? cycle / 2 : 0)) / cycle) >= 0.5;
        } else if (motion === "ear" || motion === "swing" || motion === "swivel") {
            on = frac((t + (side === "R" && motion !== "swivel" ? 2.5 : 0)) / 5) >= 0.92;
        } else if (motion === "leaf") {
            on = frac((t + (side === "R" ? 1.7 : 0)) / 3.4) >= 0.86;
        }
        return on ? move : [0, 0];
    }

    onPaint: {
        const ctx = getContext("2d");
        ctx.reset();
        if (!sprite || width <= 0 || height <= 0)
            return;
        // Physical pixels per cell; the outline ring makes the grid 18 cells.
        const px = Math.max(1, Math.floor(Math.min(width, height) * dpr / 18));
        const ox = Math.round((width * dpr - px * 18) / 2) + px;
        const oy = Math.round((height * dpr - px * 18) / 2) + px;
        const talking = phase === "speaking";
        const open = talking && frac(t / 0.44) >= 0.5;
        const dy = talking ? (open ? -0.3 : 0) : (frac(t / 1.6) >= 0.5 ? 0.2 : 0);
        const fill = (x, y, w, h, color) => {
            const x0 = ox + Math.round(x * px), y0 = oy + Math.round(y * px);
            const x1 = ox + Math.round((x + w) * px), y1 = oy + Math.round((y + h) * px);
            ctx.fillStyle = color;
            ctx.fillRect(x0 / dpr, y0 / dpr, Math.max(1, x1 - x0) / dpr, Math.max(1, y1 - y0) / dpr);
        };
        const draw = (cells, ddx, ddy) => {
            for (const c of cells)
                fill(c[0] + ddx, c[1] + ddy, 1, 1, c[2]);
        };

        draw(layers.body, 0, dy);

        const blink = frac(t / 4.4) >= 0.96;
        if (blink && layers.eyes.length) {
            let top = 99, bottom = -1;
            for (const c of layers.eyes) {
                top = Math.min(top, c[1]);
                bottom = Math.max(bottom, c[1] + 1);
            }
            const mid = (top + bottom) / 2;
            for (const c of layers.eyes)
                fill(c[0], mid - 0.15 + (c[1] + 0.5 - mid) * 0.15 + dy, 1, 0.3, c[2]);
        } else {
            draw(layers.eyes, 0, dy);
        }

        draw(open ? layers.mouthOpen : layers.mouth, 0, dy);

        for (const p of layers.parts) {
            const off = partOffset(p.motion, p.side);
            draw(p.cells, off[0], off[1] + dy);
        }
    }
}
