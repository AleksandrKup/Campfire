#version 330 core

out vec2 texture_coordinates;

void main() {
    // Generate a full-screen triangle without a vertex buffer.
    vec2 vertex_position = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2);
    texture_coordinates = vec2(vertex_position.x, 1.0 - vertex_position.y);
    gl_Position = vec4(vertex_position * 2.0 - 1.0, 0.0, 1.0);
}
