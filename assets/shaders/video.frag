#version 330 core

in vec2 texture_coordinates;
out vec4 color;

uniform sampler2D planeY;
uniform sampler2D planeU;
uniform sampler2D planeV;
uniform bool packedRgb;
uniform vec3 offset;
uniform vec3 coeffR;
uniform vec3 coeffG;
uniform vec3 coeffB;

void main() {
    if (packedRgb) {
        color = vec4(texture(planeY, texture_coordinates).rgb, 1.0);
        return;
    }
    vec3 luma_chroma = vec3(
        texture(planeY, texture_coordinates).r,
        texture(planeU, texture_coordinates).r,
        texture(planeV, texture_coordinates).r
    ) - offset;
    vec3 red_green_blue = vec3(
        dot(coeffR, luma_chroma),
        dot(coeffG, luma_chroma),
        dot(coeffB, luma_chroma)
    );
    color = vec4(clamp(red_green_blue, 0.0, 1.0), 1.0);
}
