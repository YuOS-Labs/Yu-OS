#version 440

layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;

layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec2 uSize;          // ShaderEffect item size in logical px (capsule + 2*uPad)
    vec2 uPad;           // Logical px padding around the resting capsule (x, y)
    vec4 uTint;          // rgb = neutral glass tint, a = base opacity (0..1)
    vec4 uAccent;        // rgb = live accent / music wash color, a = music mix (0..1)
    float uRadius;       // Capsule corner radius in logical px
    float uRim;          // Specular Fresnel strength (default ~1.05)
    float uLightMode;    // 1.0 = light crystal glass, 0.0 = dark smoked liquid glass
    float uVertical;     // 0.0 = horizontal dock, 1.0 = vertical dock
    float uEdgeDir;      // +1 = bottom/left (center side = +localY), -1 = top/right
    float uHoverActive;  // 0..1 smooth hover envelope
    float uHoverMain;    // Spring-smoothed cursor pos along dock axis from item start (logical px)
    float uHoverCross;   // -1 at screen-edge rim .. +1 at screen-center rim
    float uHoverVel;     // Cursor velocity along dock axis (logical px/s)
    float uHoverRadius;  // Gaussian droplet sigma in logical px (~28)
};

float sdRoundedBox(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + r;
    return length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

float ambLayer(vec2 uv, float cx, float k) {
    return k * max(0.0, 1.0 - length((uv - vec2(cx, 0.5)) / vec2(0.42, 1.5)) / 0.72);
}

// Lucent Gaussian droplet swell (+8.5px peak) with capillary pinches (-1.8px at +/-2.5 sigma)
// and velocity lean (trailing edge stretches like liquid surface tension).
float dropletPx(float mainPos, float cursorMain, float sig) {
    float dx = mainPos - cursorMain;
    float lean = clamp(uHoverVel / 1400.0, -1.0, 1.0);
    float R = sig * (1.0 - 0.30 * lean * tanh(1.5 * dx / sig));
    float u2 = (dx * dx) / (R * R);
    return uHoverActive * (13.71 * exp(-0.5 * u2) - 5.21 * exp(-0.125 * u2));
}

// Deformed capsule SDF in local capsule-aligned coordinates (x = along dock, y = across dock).
float sdPill(vec2 lp, vec2 hp, float r, float cursorMain, float sig) {
    float b = dropletPx(lp.x, cursorMain, sig);
    float riding = smoothstep(0.1, 0.9, -uHoverCross);
    float bc = b * (1.0 - 0.25 * riding);
    float be = b * 0.32 * riding;
    float bPos = uEdgeDir > 0.0 ? bc : be;
    float bNeg = uEdgeDir > 0.0 ? be : bc;
    float reach = 2.5 * sig;
    float sR = uHoverActive * 3.0 * smoothstep(hp.x - reach, hp.x, cursorMain);
    float sL = uHoverActive * 3.0 * smoothstep(hp.x - reach, hp.x, -cursorMain);
    vec2 hb = vec2(hp.x + 0.5 * (sL + sR), hp.y + 0.5 * (bPos + bNeg));
    vec2 c = vec2(0.5 * (sR - sL), 0.5 * (bPos - bNeg));
    return sdRoundedBox(lp - c, hb, clamp(r + 0.5 * (bPos + bNeg), 0.0, min(hb.x, hb.y)));
}

void main() {
    // Canvas-centered coordinates: p.x right (+), p.y up (+).
    vec2 halfSize = uSize * 0.5;
    vec2 p = vec2((qt_TexCoord0.x - 0.5) * uSize.x, (0.5 - qt_TexCoord0.y) * uSize.y);

    // Local capsule coordinates: lp.x along dock length, lp.y across dock thickness.
    bool vert = uVertical > 0.5;
    vec2 lp = vert ? vec2(-p.y, p.x) : p;
    vec2 halfLocal = vert ? vec2(halfSize.y, halfSize.x) : halfSize;
    vec2 padLocal = vert ? vec2(uPad.y, uPad.x) : uPad;
    vec2 hp = max(vec2(4.0), halfLocal - padLocal);
    vec2 pillSize = hp * 2.0;
    float r = min(uRadius, min(hp.x, hp.y));

    float sig = max(uHoverRadius, 12.0);
    float cursorMain = uHoverMain - halfLocal.x;

    float d = sdPill(lp, hp, r, cursorMain, sig);

    // Outward unit normal in local capsule coords from SDF finite differences.
    vec2 eps = vec2(1.0, 0.0);
    vec2 n = vec2(
        sdPill(lp + eps.xy, hp, r, cursorMain, sig) - sdPill(lp - eps.xy, hp, r, cursorMain, sig),
        sdPill(lp + eps.yx, hp, r, cursorMain, sig) - sdPill(lp - eps.yx, hp, r, cursorMain, sig)
    );
    n = normalize(n + vec2(1e-6));

    float dxc = lp.x - cursorMain;
    float prox = uHoverActive * exp(-0.5 * dxc * dxc / (sig * sig));
    vec2 puv = (lp + hp) / pillSize;

    // Curved meniscus: glass rises from 0 at rim to 1 on the flat, 26 logical px inward.
    float s = clamp(-d / 26.0, 0.0, 1.0);
    float h = sqrt(max(0.0, 1.0 - (1.0 - s) * (1.0 - s)));
    float rimF = 1.0 - h;

    // Translucent crystal glass body composited over Hyprland's native 3-pass live Kawase blur.
    // Pure neutral frosted crystal white in light mode (zero grey/blue cast); smoked liquid glass in dark mode.
    float alphaScale = clamp(uTint.a / 0.94, 0.35, 1.15);
    float bodyAlpha = mix(0.56, 0.62, uLightMode) * alphaScale;
    float upperFrac = vert ? (-lp.x / max(hp.x, 1.0)) : (lp.y / max(hp.y, 1.0));
    vec3 col = mix(uTint.rgb * mix(0.92, 0.975, uLightMode), uTint.rgb, smoothstep(-1.0, 1.0, upperFrac));

    // Subtle meniscus optical thickness & inner bevel shading.
    float inner = smoothstep(-16.0, 0.0, d);
    float bottomShade = vert ? 0.55 : (0.55 + 0.45 * clamp(-n.y, 0.0, 1.0));
    col *= 1.0 - mix(0.14, 0.028, uLightMode) * inner * inner * bottomShade;

    // Subtle prism chromatic iridescence along the outermost 2.2px curved glass bevel (faded under droplet).
    float bevel2 = smoothstep(-2.4, 0.0, d) * (1.0 - smoothstep(0.0, 0.6, d)) * (1.0 - prox);
    float prismPhase = atan(n.y, n.x) * 2.0 + puv.x * 3.14159;
    vec3 prismTint = 0.5 + 0.5 * cos(prismPhase + vec3(0.0, 2.094, 4.188));
    col = mix(col, mix(col, prismTint, 0.35), bevel2 * mix(0.28, 0.14, uLightMode) * uRim);

    // Music ambiance wash inside the deformed glass capsule.
    float ambMix = uAccent.a;
    vec3 hl = mix(vec3(1.0), uAccent.rgb, 0.45 * ambMix);
    col = mix(col, uAccent.rgb, ambLayer(puv, 0.50, 0.22) * ambMix);
    col += uAccent.rgb * pow(rimF, 2.0) * 0.14 * ambMix;

    // Dual-layer Fresnel rim, thick-glass top-lip bevel light, wet-crystal diagonal sheen, bottom caustic.
    float topLit = vert ? smoothstep(0.0, 0.95, -n.x) : smoothstep(0.0, 0.95, n.y);
    float botLit = vert ? smoothstep(0.25, 0.9, n.x) : smoothstep(0.25, 0.9, -n.y);
    float fresnel = smoothstep(-1.2, 0.0, d) * (1.0 - smoothstep(0.0, 0.7, d));

    // Crisp specular edge highlight (boosts alpha at the rim so the glass edge stays luminous).
    float rimSpec = fresnel * uRim * mix(0.26 + 0.42 * topLit + 0.14 * botLit, 0.55 + 0.35 * topLit + 0.15 * botLit, uLightMode);
    col = mix(col, hl, rimSpec);
    bodyAlpha = clamp(bodyAlpha + rimSpec * mix(0.24, 0.30, uLightMode), 0.0, 0.96);

    // Subtle crisp hairline definition right at the outer contour so light glass stands off white windows.
    float contour = smoothstep(-1.2, -0.2, d) * (1.0 - smoothstep(-0.2, 0.8, d));
    col = mix(col, mix(vec3(1.0), vec3(0.12, 0.14, 0.18), uLightMode), contour * mix(0.14, 0.10, uLightMode) * uRim);

    // Thick-glass upper bevel highlight + glossy top sheen.
    float lip = pow(rimF, 1.35) * topLit * (1.0 - fresnel) * mix(0.28, 0.38, uLightMode) * uRim;
    col = mix(col, hl, lip);
    float topSheen = smoothstep(0.05, 1.0, upperFrac) * (1.0 - fresnel) * mix(0.10, 0.22, uLightMode) * uRim;
    col = mix(col, hl, topSheen);

    // Wet-crystal slanted specular reflection bands across the glass face.
    float slant = lp.x + 0.85 * hp.x - 1.3 * lp.y;
    float gap = slant - 26.0;
    float diag = 0.075 * exp(-0.5 * slant * slant / (14.0 * 14.0))
               + 0.050 * exp(-0.5 * gap * gap / (4.0 * 4.0));
    col = mix(col, hl, diag * step(d, 0.0) * (1.0 - fresnel) * uRim);

    // Bottom inner caustic reflection focused through the curved glass.
    float caustic = pow(rimF, 1.6) * botLit * (1.0 - fresnel) * mix(0.15, 0.22, uLightMode) * uRim;
    col = mix(col, hl, caustic);

    // Specular glint & lens luminance gliding smoothly along the deformed droplet rim with the cursor.
    float centreSide = uEdgeDir > 0.0 ? smoothstep(0.0, 0.95, n.y) : smoothstep(0.0, 0.95, -n.y);
    float band = smoothstep(-5.5, -0.5, d) * (1.0 - smoothstep(-0.5, 0.7, d));
    float glint = uHoverActive * exp(-(dxc * dxc) / (1.44 * sig * sig)) * band;
    float glintW = glint * uRim * (0.48 * centreSide + 0.16);
    col = mix(col, hl, glintW);
    bodyAlpha = clamp(bodyAlpha + glintW * 0.28 + prox * 0.06, 0.0, 0.98);

    // Anti-aliased deformed SDF mask + two-layer drop shadow cast from the exact same deformed SDF.
    float mask = 1.0 - smoothstep(-0.75, 0.75, d);
    vec2 shadowOff1 = vert ? vec2(0.0, uEdgeDir > 0.0 ? -2.0 : 2.0) : vec2(0.0, 2.0);
    vec2 shadowOff2 = vert ? vec2(0.0, uEdgeDir > 0.0 ? -5.0 : 5.0) : vec2(0.0, 5.0);
    float ds = sdPill(lp + shadowOff1, hp, r, cursorMain, sig);
    float dsw = sdPill(lp + shadowOff2, hp, r, cursorMain, sig);
    float contact = mix(0.24, 0.09, uLightMode) * (1.0 - smoothstep(-1.0, 4.5, ds));
    float penumbra = 1.0 - smoothstep(-4.0, 16.0, dsw);
    float penWeight = mix(0.22, 0.09, uLightMode);
    float shadow = contact + penWeight * penumbra * penumbra * (1.0 - contact);

    // Subtle ambient music glow outside the deformed capsule.
    float glow = 0.42 * ambMix * (1.0 - smoothstep(-5.0, 18.0, d));

    // Premultiplied alpha composite: translucent liquid glass inside `mask`, soft shadow + glow outside.
    float glassA = bodyAlpha * mask;
    float outShadowA = (shadow + glow - shadow * glow) * (1.0 - mask);
    vec3 outRgb = clamp(col, vec3(0.0), vec3(1.0)) * glassA + glow * uAccent.rgb * (1.0 - mask);
    float finalA = glassA + outShadowA;

    fragColor = vec4(outRgb, finalA) * qt_Opacity;
}
