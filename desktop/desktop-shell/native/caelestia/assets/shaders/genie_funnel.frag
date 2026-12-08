#version 440

layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;

layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec2 uScreenSize;    // Full overlay size in logical px
    vec4 uWinRect;       // (left, top, right, bottom) of window in logical px
    vec4 uIconRect;      // (left, top, right, bottom) of target dock icon in logical px
    float uVertical;     // 0.0 = vertical funnel (bottom/top dock), 1.0 = horizontal funnel (left/right dock)
    float uFlipped;      // 0.0 = funnel toward +main (bottom/right), 1.0 = funnel toward -main (top/left)
    float uNear;         // Leading edge in solved funnel space (logical px)
    float uFar;          // Trailing edge in solved funnel space (logical px)
    float uBend;         // Phase-A pinch progress (bezier PINCH)
    float uFloor;        // Smootherstep floor so at p=1 entire funnel is icon-wide
    float uCornerRadius; // Window corner rounding in logical px (12)
};

layout(binding = 1) uniform sampler2D uWindowTex;

float smoother(float x) {
    float t = clamp(x, 0.0, 1.0);
    return t * t * t * (t * (6.0 * t - 15.0) + 10.0);
}

float sdRoundedBox(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + r;
    return length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

void main() {
    float spanMain = uNear - uFar;
    if (spanMain < 0.75) {
        fragColor = vec4(0.0);
        return;
    }

    vec2 px = qt_TexCoord0 * uScreenSize;
    bool horizFunnel = uVertical > 0.5;

    // Decompose screen coordinates into (main = pour direction, cross = pinched width).
    float mainCoord = horizFunnel ? px.x : px.y;
    float crossCoord = horizFunnel ? px.y : px.x;

    float wMain0 = horizFunnel ? uWinRect.x : uWinRect.y;
    float wMain1 = horizFunnel ? uWinRect.z : uWinRect.w;
    float wCross0 = horizFunnel ? uWinRect.y : uWinRect.x;
    float wCross1 = horizFunnel ? uWinRect.w : uWinRect.z;

    float iMain0 = horizFunnel ? uIconRect.x : uIconRect.y;
    float iMain1 = horizFunnel ? uIconRect.z : uIconRect.w;
    float iCross0 = horizFunnel ? uIconRect.y : uIconRect.x;
    float iCross1 = horizFunnel ? uIconRect.w : uIconRect.z;

    // Mirror main axis when dock is on top or left (exact Lucent Rf::flip symmetry).
    bool flipped = uFlipped > 0.5;
    float m = flipped ? -mainCoord : mainCoord;
    float wFar = flipped ? -wMain1 : wMain0;
    float iFar = flipped ? -iMain1 : iMain0;

    // Anti-aliased coverage along the leading/trailing ends of the funnel.
    float mainCov = smoothstep(uFar - 0.75, uFar + 0.75, m) * (1.0 - smoothstep(uNear - 0.75, uNear + 0.75, m));
    if (mainCov <= 0.001) {
        fragColor = vec4(0.0);
        return;
    }

    float a = clamp((m - uFar) / spanMain, 0.0, 1.0);

    // Real macOS Genie outer S-curve:
    // Holds full width in the upper travel, curves smoothly through the waist as it approaches
    // the panel, and ONLY converges to the sharp 4px point right at the Dock icon (t = 1.0).
    float yPos = mix(uFar, uNear, a);
    float iTarget = flipped ? -iMain0 : iMain1;
    float totalTravel = max(1.0, iTarget - wFar);
    float t = clamp((yPos - wFar) / totalTravel, 0.0, 1.0);
    float u = smoother(pow(t, 1.65));
    float pinch = uBend * u;

    float edge0 = mix(wCross0, iCross0, pinch);
    float edge1 = mix(wCross1, iCross1, pinch);
    float rowSpan = edge1 - edge0;
    if (rowSpan < 0.75) {
        fragColor = vec4(0.0);
        return;
    }

    // Fractional anti-aliased coverage across the curved funnel walls.
    float crossCov = smoothstep(edge0 - 0.85, edge0 + 0.85, crossCoord)
                   * (1.0 - smoothstep(edge1 - 0.85, edge1 + 0.85, crossCoord));
    if (crossCov <= 0.001) {
        fragColor = vec4(0.0);
        return;
    }

    float srcMain = flipped ? (1.0 - a) : a;
    float srcCross = clamp((crossCoord - edge0) / rowSpan, 0.0, 1.0);
    vec2 srcUV = horizFunnel ? vec2(srcMain, srcCross) : vec2(srcCross, srcMain);

    // Preserve window rounded corners cleanly as the window morphs.
    vec2 winSize = max(vec2(1.0), uWinRect.zw - uWinRect.xy);
    vec2 winP = (srcUV - 0.5) * winSize;
    float cr = min(uCornerRadius, min(winSize.x, winSize.y) * 0.5);
    float cornerCov = 1.0 - smoothstep(-0.75, 0.75, sdRoundedBox(winP, winSize * 0.5, cr));

    // Trilinear mipmap LOD from cross-axis squeeze so text in the narrow neck never shimmers.
    float origCross = max(1.0, wCross1 - wCross0);
    float squeeze = max(1.0, origCross / max(rowSpan, 1.0));
    float lod = clamp(log2(squeeze) * 0.85, 0.0, 5.0);

    vec4 texCol = textureLod(uWindowTex, srcUV, lod);
    // Subtle specular sheen along the curved funnel waist for depth.
    float waist = sin(3.14159265 * pinch) * (1.0 - abs(srcCross * 2.0 - 1.0));
    texCol.rgb += vec3(0.045) * waist * texCol.a;

    float cov = mainCov * crossCov * cornerCov;
    fragColor = texCol * (cov * qt_Opacity);
}
