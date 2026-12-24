#version 440

layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;

layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    float uPad;     // Room around the glass for its shadow
    float uRadius;
    float uLight;   // 1 light glass, 0 dark glass
    float uLift;    // How far the glass floats: 1 a panel, less for small things
    vec2 uSize;     // Item size with the shadow room
    vec4 uTint;     // a is how solid the glass is
    vec4 uHole;     // Glass lying on top (x, y, half width, half height from the centre), cut out
    float uHoleRadius;
    vec2 uPool;     // The edge it drops from (y from the centre), and how far the two still cling:
                    // positive when that edge is above, negative when it is below
};

float box(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + r;
    return length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

float shade(vec2 p, vec2 b, float r, float drop, float soft) {
    float s = 1.0 - smoothstep(-soft, soft, box(p - vec2(0.0, drop), b, r));
    return s * s;
}

void main() {
    vec2 p = (qt_TexCoord0 - 0.5) * uSize;
    vec2 b = uSize * 0.5 - uPad;
    float r = min(uRadius, min(b.x, b.y));
    float d = box(p, b, r);
    float cling = abs(uPool.y);
    if (cling > 0.0) {
        float away = (p.y - uPool.x) * sign(uPool.y);
        float near = max(cling - abs(d - away), 0.0) / cling;
        d = min(d, away) - near * near * cling * 0.25;
    }

    // Which way the edge faces: -1 up, 1 down.
    vec2 q = abs(p) - b + r;
    float facing = (q.x > 0.0 && q.y > 0.0 ? normalize(q).y : step(q.x, q.y)) * sign(p.y);
    float up = smoothstep(0.0, 1.0, -facing);
    float down = smoothstep(0.0, 1.0, facing);

    float height = 0.5 - p.y / (2.0 * b.y);
    vec3 col = uTint.rgb * mix(mix(0.93, 0.978, uLight), 1.0, height);
    float alpha = uTint.a;

    // Light gathers under the upper lip and, fainter, along the bottom.
    float glow = exp(min(d, 0.0) / 7.0);
    col = mix(col, vec3(1.0), glow * (up * mix(0.10, 0.34, uLight) + down * mix(0.035, 0.14, uLight)));

    // A bright inner line with a dark one outside it keeps the edge crisp over anything.
    float inner = smoothstep(-2.0, -1.0, d) * (1.0 - smoothstep(-1.0, 0.0, d));
    float line = inner * mix(0.12 + 0.20 * up + 0.05 * down, 0.55 + 0.40 * up + 0.10 * down, uLight);
    col = mix(col, vec3(1.0), line);
    alpha = min(0.98, alpha + line * 0.25);
    float outer = smoothstep(-1.0, 0.0, d);
    col = mix(col, vec3(0.0), outer * mix(0.55, 0.16, uLight));

    float mask = 1.0 - smoothstep(-0.5, 0.5, d);
    float contact = shade(p, b, r, 1.5, 4.0) * mix(0.34, 0.13, uLight);
    float ambient = shade(p, b, r, 9.0 * uLift, 8.0 + 20.0 * uLift) * mix(0.46, 0.17, uLight);
    float shadow = (contact + ambient * (1.0 - contact)) * (1.0 - mask);

    if (uHole.z > 0.0) {
        float open = smoothstep(-0.5, 0.5, box(p - uHole.xy, uHole.zw, min(uHoleRadius, min(uHole.z, uHole.w))));
        mask *= open;
        shadow *= open;
    }

    // Less than one step of noise hides banding in the soft gradients.
    float noise = (fract(sin(dot(gl_FragCoord.xy, vec2(12.9898, 78.233))) * 43758.5453) - 0.5) / 255.0;
    fragColor = vec4(col * alpha * mask + noise * mask, alpha * mask + shadow) * qt_Opacity;
}
