#version 440

layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;

layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec2 uSize;          // ShaderEffect item size in logical px (capsule + 2*uPad)
    vec2 uPad;           // Logical px padding around the resting capsule (x, y)
    vec4 uScreenRect;    // (itemX/screenW, itemY/screenH, itemW/screenW, itemH/screenH)
    vec4 uTint;          // rgb = veil color, a = base opacity (0..1)
    vec4 uAccent;        // rgb = live accent / music wash color, a = music mix (0..1)
    float uRadius;       // Capsule corner radius in logical px
    float uRefract;      // Meniscus inward refraction strength in logical px (default ~16)
    float uRim;          // Specular Fresnel strength (default ~1.0)
    float uVibrancy;     // Luminance-preserving saturation boost (default ~1.28)
    float uLightMode;    // 1.0 = light glass, 0.0 = dark glass
    float uVertical;     // 0.0 = horizontal dock, 1.0 = vertical dock
    float uEdgeDir;      // +1 = bottom/left (center side = +localY), -1 = top/right
    float uHoverActive;  // 0..1 smooth hover envelope
    float uHoverMain;    // Spring-smoothed cursor pos along dock axis from item start (logical px)
    float uHoverCross;   // -1 at screen-edge rim .. +1 at screen-center rim
    float uHoverVel;     // Cursor velocity along dock axis (logical px/s)
    float uHoverRadius;  // Gaussian droplet sigma in logical px (~28)
};

layout(binding = 1) uniform sampler2D uBackdrop;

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

// Barely softened live desktop seen through the clear curved meniscus rim.
vec3 sampleClear(vec2 uv) {
    return textureLod(uBackdrop, clamp(uv, vec2(0.002), vec2(0.998)), 0.45).rgb;
}

// Creamy 9-tap circular Gaussian over hardware mipmap pyramid (zero Kawase diamond artifacts).
vec3 sampleFrost(vec2 uv, vec2 texelStep) {
    vec2 r = texelStep * 5.2;
    vec3 acc = textureLod(uBackdrop, clamp(uv, vec2(0.002), vec2(0.998)), 2.2).rgb * 0.24;
    acc += textureLod(uBackdrop, clamp(uv + vec2(r.x, 0.0), vec2(0.002), vec2(0.998)), 2.2).rgb * 0.095;
    acc += textureLod(uBackdrop, clamp(uv - vec2(r.x, 0.0), vec2(0.002), vec2(0.998)), 2.2).rgb * 0.095;
    acc += textureLod(uBackdrop, clamp(uv + vec2(0.0, r.y), vec2(0.002), vec2(0.998)), 2.2).rgb * 0.095;
    acc += textureLod(uBackdrop, clamp(uv - vec2(0.0, r.y), vec2(0.002), vec2(0.998)), 2.2).rgb * 0.095;
    vec2 d = r * 0.7071;
    acc += textureLod(uBackdrop, clamp(uv + vec2(d.x, d.y), vec2(0.002), vec2(0.998)), 2.2).rgb * 0.095;
    acc += textureLod(uBackdrop, clamp(uv + vec2(-d.x, d.y), vec2(0.002), vec2(0.998)), 2.2).rgb * 0.095;
    acc += textureLod(uBackdrop, clamp(uv + vec2(d.x, -d.y), vec2(0.002), vec2(0.998)), 2.2).rgb * 0.095;
    acc += textureLod(uBackdrop, clamp(uv + vec2(-d.x, -d.y), vec2(0.002), vec2(0.998)), 2.2).rgb * 0.095;
    return acc;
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

    // Convert outward normal to screen-UV direction (u right, v down).
    vec2 uvNormal = vert ? vec2(n.y, n.x) : vec2(n.x, -n.y);

    float dxc = lp.x - cursorMain;
    float prox = uHoverActive * exp(-0.5 * dxc * dxc / (sig * sig));
    vec2 puv = (lp + hp) / pillSize;

    // Curved meniscus: glass rises from 0 at rim to 1 on the flat, 26 logical px inward.
    float s = clamp(-d / 26.0, 0.0, 1.0);
    float h = sqrt(max(0.0, 1.0 - (1.0 - s) * (1.0 - s)));
    float rimF = 1.0 - h;
    float bend = pow(rimF, 1.85);

    vec2 pxToScreenUV = uScreenRect.zw / max(uSize, vec2(1.0));
    vec2 screenUV = uScreenRect.xy + qt_TexCoord0 * uScreenRect.zw;

    // Meniscus Snell inward refraction: live desktop lines bow around the glass edge.
    vec2 uv = screenUV - uvNormal * bend * uRefract * (1.0 + 0.35 * prox) * pxToScreenUV;

    // Cursor liquid lens: subtle radial magnification inside the Gaussian droplet.
    vec2 cursorItemUV = vert
        ? vec2(0.5, clamp(uHoverMain / max(uSize.y, 1.0), 0.0, 1.0))
        : vec2(clamp(uHoverMain / max(uSize.x, 1.0), 0.0, 1.0), 0.5);
    vec2 lensCenter = uScreenRect.xy + cursorItemUV * uScreenRect.zw;
    vec2 toC = uv - lensCenter;
    vec2 toCPx = toC / max(pxToScreenUV, vec2(1e-6));
    float lens = 0.12 * prox * (1.0 - 0.5 * clamp(length(toCPx) / max(hp.y * 2.0, 1.0), 0.0, 1.0));
    uv = lensCenter + toC * (1.0 - lens);

    // Prism chromatic dispersion along outer 2px bevel only, faded out under cursor droplet.
    float bevel2 = smoothstep(-2.2, 0.0, d);
    vec2 disp = uvNormal * 1.45 * bevel2 * (1.0 - prox) * pxToScreenUV;

    // Clear rim + velvety frosted center (Lucent meniscus clarity curve).
    float sharpMix = mix(0.24, 0.92, pow(rimF, 0.85));
    vec3 frR = sampleFrost(uv + disp, pxToScreenUV);
    vec3 frG = sampleFrost(uv, pxToScreenUV);
    vec3 frB = sampleFrost(uv - disp, pxToScreenUV);
    vec3 clR = sampleClear(uv + disp);
    vec3 clG = sampleClear(uv);
    vec3 clB = sampleClear(uv - disp);

    vec3 col;
    col.r = mix(frR.r, clR.r, sharpMix);
    col.g = mix(frG.g, clG.g, sharpMix);
    col.b = mix(frB.b, clB.b, sharpMix);

    // Luminance-preserving vibrancy boost so colors glow cleanly through the liquid glass.
    float luma = dot(col, vec3(0.2126, 0.7152, 0.0722));
    col = max(mix(vec3(luma), col, uVibrancy), vec3(0.0));

    // Adaptive glass veil (light frosted crystal vs dark smoked liquid glass).
    float lightVeil = clamp(0.46 * uTint.a + 0.12 * (1.0 - luma), 0.14, 0.82);
    float darkVeil = clamp(0.44 * uTint.a + 0.10 * smoothstep(0.35, 0.95, luma), 0.16, 0.84);
    float veil = mix(darkVeil, lightVeil, uLightMode);
    col = mix(col, uTint.rgb, veil);

    // Soft inner ambient shadow for glass thickness depth.
    float inner = smoothstep(-16.0, 0.0, d);
    float bottomShade = vert ? 0.55 : (0.55 + 0.45 * clamp(-n.y, 0.0, 1.0));
    col *= 1.0 - mix(0.09, 0.045, uLightMode) * inner * inner * bottomShade;

    // Music ambiance wash inside the deformed glass capsule.
    float ambMix = uAccent.a;
    vec3 hl = mix(vec3(1.0), uAccent.rgb, 0.48 * ambMix);
    col += uAccent.rgb * pow(rimF, 2.0) * 0.14 * ambMix;

    // Dual-layer Fresnel rim, top-lip bevel light, wet-crystal diagonal sheen, bottom caustic.
    float topLit = vert ? smoothstep(0.0, 0.95, -n.x) : smoothstep(0.0, 0.95, n.y);
    float botLit = vert ? smoothstep(0.25, 0.9, n.x) : smoothstep(0.25, 0.9, -n.y);
    float fresnel = smoothstep(-1.1, 0.0, d) * (1.0 - smoothstep(0.0, 0.65, d));
    float fresnelStrength = mix(0.22 + 0.40 * topLit + 0.14 * botLit, 0.48 + 0.42 * topLit + 0.16 * botLit, uLightMode);
    col = mix(col, hl, fresnel * uRim * fresnelStrength);

    // Subtle crisp definition outline just inside/at rim so bright glass stands off white windows.
    float defLine = smoothstep(-1.8, -0.8, d) * (1.0 - smoothstep(-0.3, 0.7, d));
    col *= 1.0 - defLine * mix(0.18, 0.13, uLightMode) * step(0.001, uRim);

    // Thick-glass upper bevel highlight + subtle top sheen.
    col = mix(col, hl, pow(rimF, 1.35) * topLit * (1.0 - fresnel) * mix(0.30, 0.36, uLightMode) * uRim);
    float upperFrac = vert ? (-lp.x / max(hp.x, 1.0)) : (lp.y / max(hp.y, 1.0));
    col = mix(col, hl, smoothstep(0.05, 1.0, upperFrac) * (1.0 - fresnel) * mix(0.09, 0.16, uLightMode) * uRim);

    // Wet-crystal slanted specular reflections across the glass face.
    float slant = lp.x + 0.85 * hp.x - 1.3 * lp.y;
    float gap = slant - 26.0;
    float diag = 0.065 * exp(-0.5 * slant * slant / (14.0 * 14.0))
               + 0.045 * exp(-0.5 * gap * gap / (4.0 * 4.0));
    col = mix(col, hl, diag * step(d, 0.0) * (1.0 - fresnel) * uRim);

    // Bottom caustic reflection focused through the curved glass.
    col = mix(col, hl, pow(rimF, 1.6) * botLit * (1.0 - fresnel) * 0.14 * uRim);

    // Specular glint gliding smoothly along the deformed droplet rim with the cursor.
    float centreSide = uEdgeDir > 0.0 ? smoothstep(0.0, 0.95, n.y) : smoothstep(0.0, 0.95, -n.y);
    float band = smoothstep(-5.0, -0.5, d) * (1.0 - smoothstep(-0.5, 0.65, d));
    float glint = uHoverActive * exp(-(dxc * dxc) / (1.44 * sig * sig)) * band;
    col = mix(col, hl, glint * uRim * (0.44 * centreSide + 0.14));

    // Music ambient wash layers inside deformed capsule.
    col = mix(col, uAccent.rgb, ambLayer(puv, 0.50, 0.20) * ambMix);

    // Anti-aliased capsule mask + two-layer drop shadow cast from the exact same deformed SDF.
    float alpha = 1.0 - smoothstep(-0.75, 0.75, d);
    vec2 shadowOff1 = vert ? vec2(0.0, uEdgeDir > 0.0 ? -2.0 : 2.0) : vec2(0.0, 2.0);
    vec2 shadowOff2 = vert ? vec2(0.0, uEdgeDir > 0.0 ? -5.0 : 5.0) : vec2(0.0, 5.0);
    float ds = sdPill(lp + shadowOff1, hp, r, cursorMain, sig);
    float dsw = sdPill(lp + shadowOff2, hp, r, cursorMain, sig);
    float contact = mix(0.24, 0.11, uLightMode) * (1.0 - smoothstep(-1.0, 5.0, ds));
    float penumbra = 1.0 - smoothstep(-4.0, 17.0, dsw);
    float penWeight = mix(0.22, 0.11, uLightMode);
    float shadow = contact + penWeight * penumbra * penumbra * (1.0 - contact);

    // Subtle ambient music glow outside the capsule.
    float glow = 0.42 * ambMix * (1.0 - smoothstep(-5.0, 18.0, d));
    float outA = shadow + glow - shadow * glow;
    vec3 outRgb = clamp(col, vec3(0.0), vec3(1.0)) * alpha + (1.0 - alpha) * glow * uAccent.rgb;
    float finalA = alpha + (1.0 - alpha) * outA;

    fragColor = vec4(outRgb, finalA) * qt_Opacity;
}
