#version 440

// A picture with a growing round hole in it.

layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;

layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    float uRadius;
    vec2 uSize;
    vec2 uFrom; // Centre of the hole
};
layout(binding = 1) uniform sampler2D source;

void main() {
    const float SOFT = 14.0;
    float d = distance(qt_TexCoord0 * uSize, uFrom) - uRadius;
    fragColor = texture(source, qt_TexCoord0) * smoothstep(-SOFT, SOFT, d) * qt_Opacity;
}
