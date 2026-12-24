#version 440

// Breaks a picture into dust that drifts up and to the right, beginning at the left edge.

layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;

layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    float uProgress; // 0 whole, 1 gone
    float uPad;      // Room around the picture for the dust
    vec2 uSize;      // Item size with that room
};
layout(binding = 1) uniform sampler2D source;

float hash(vec2 p) {
    p = fract(p * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}

void main() {
    const float GRAIN = 2.5;
    vec2 p = qt_TexCoord0 * uSize;
    vec2 inner = uSize - 2.0 * uPad;
    vec4 dust = vec4(0.0);

    // A grain seen here came from somewhere to the lower left. Look along its way.
    for (int i = 0; i < 10; ++i) {
        float back = float(i) / 10.0;
        vec2 from = p - vec2(46.0, -34.0) * back;
        vec2 cell = floor(from / GRAIN);
        float seed = hash(cell);
        vec2 at = (cell + 0.5) * GRAIN - uPad;
        if (any(lessThan(at, vec2(0.0))) || any(greaterThan(at, inner)))
            continue;
        // Each grain lets go at its own time, the ones on the left first.
        float start = at.x / inner.x * 0.45 + seed * 0.2;
        float age = clamp((uProgress - start) / 0.35, 0.0, 1.0);
        vec2 drift = vec2(46.0, -34.0) * age * age * (0.5 + 0.5 * seed)
            + vec2(hash(cell + 7.0) - 0.5, hash(cell + 13.0) - 0.5) * 26.0 * age;
        vec2 now = (cell + 0.5) * GRAIN + drift;
        float size = GRAIN * 0.5 * (1.0 - 0.6 * age);
        vec2 d = abs(p - now);
        if (max(d.x, d.y) > size + (age == 0.0 ? 0.01 : 0.0))
            continue;
        vec2 uv = age == 0.0 ? (p - uPad) / inner : at / inner;
        vec4 c = texture(source, uv) * (1.0 - age * age);
        dust = c + dust * (1.0 - c.a);
    }
    fragColor = dust * qt_Opacity;
}
