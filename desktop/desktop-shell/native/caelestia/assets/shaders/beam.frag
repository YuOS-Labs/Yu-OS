#version 440

// Light that runs round the edge of a window, with what lies on top of it left out.

layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;

layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    float uPad;    // Room around the window for the glow
    float uRadius;
    float uHead;   // Where the light is, 0 to 1 clockwise from the top left
    vec2 uSize;    // Item size with that room
    vec4 uOver0;   // Windows on top: x, y, width, height in the item
    vec4 uOver1;
    vec4 uOver2;
    vec4 uOver3;
};

float box(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + r;
    return length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

float clear(vec2 p, vec4 over) {
    if (over.z <= 0.0)
        return 1.0;
    return smoothstep(-0.5, 0.5, box(p - over.xy - over.zw * 0.5, over.zw * 0.5, 12.0));
}

void main() {
    vec2 at = qt_TexCoord0 * uSize;
    vec2 p = at - uSize * 0.5;
    vec2 b = uSize * 0.5 - uPad;
    float d = box(p, b, uRadius);

    // How far along the edge this is.
    vec2 q = clamp(p, -b, b);
    vec2 gap = b - abs(q);
    float s = gap.y <= gap.x ? (p.y < 0.0 ? q.x + b.x : 2.0 * b.x + 2.0 * b.y + (b.x - q.x))
                             : (p.x > 0.0 ? 2.0 * b.x + q.y + b.y : 4.0 * b.x + 2.0 * b.y + (b.y - q.y));
    float behind = fract(uHead - s / (4.0 * (b.x + b.y)));

    float light = exp(-behind * 7.0) * smoothstep(1.0, 0.985, behind);
    vec3 tail = mix(vec3(0.0, 0.36, 1.0), vec3(0.48, 0.33, 1.0), smoothstep(0.08, 0.36, behind));
    vec3 hue = mix(vec3(0.62, 0.86, 1.0), tail, smoothstep(0.0, 0.07, behind));

    float line = 1.0 - smoothstep(0.6, 1.8, abs(d - 0.5));
    float glow = d > 0.0 ? exp(-d / 7.0) : exp(d / 5.0) * 0.7;
    float a = line * (0.34 + 0.66 * light) + glow * light * 0.6 + glow * 0.07;
    a = min(1.0, a) * clear(at, uOver0) * clear(at, uOver1) * clear(at, uOver2) * clear(at, uOver3);
    fragColor = vec4(mix(vec3(0.0, 0.36, 1.0), hue, light) * a, a) * qt_Opacity;
}
