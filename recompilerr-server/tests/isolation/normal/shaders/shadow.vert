#version 460
#extension GL_EXT_texture_shadow_lod : require
layout(binding = 0) uniform sampler2DArrayShadow shadow;
void main() {
    gl_Position = vec4(textureLod(shadow, vec4(0.0), 0.0));
}
