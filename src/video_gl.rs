use crate::video::Decoded;
use eframe::{
    egui,
    glow::{self, HasContext},
};
use std::sync::{Arc, Mutex};

// Keep the decoded planes planar. Convert YUV -> RGB on the GPU instead of
// making and uploading a full 4K RGBA allocation sixty times per second.
#[derive(Default)]
pub struct Renderer {
    resources: Arc<Mutex<Option<Resources>>>,
}
struct Resources {
    program: glow::Program,
    vao: glow::VertexArray,
    textures: [glow::Texture; 3],
    size: [u32; 2],
    last: u64,
}
impl Renderer {
    pub fn show(&self, ui: &mut egui::Ui, frame: Arc<Decoded>, size: egui::Vec2) {
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let state = self.resources.clone();
        ui.painter().add(egui::PaintCallback {
            rect,
            callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |_info, painter| {
                let gl = painter.gl();
                let Ok(mut state) = state.lock() else {
                    return;
                };
                if state.is_none() {
                    match Resources::new(gl) {
                        Ok(resources) => *state = Some(resources),
                        Err(error) => {
                            eprintln!("video renderer: {error}");
                            return;
                        }
                    }
                }
                if let Some(resources) = state.as_mut() {
                    resources.paint(gl, &frame);
                }
            })),
        });
    }
    pub fn destroy(&mut self, gl: &glow::Context) {
        if let Some(resources) = self.resources.lock().unwrap().take() {
            unsafe {
                gl.delete_program(resources.program);
                gl.delete_vertex_array(resources.vao);
                for texture in resources.textures {
                    gl.delete_texture(texture);
                }
            }
        }
    }
}
impl Resources {
    fn new(gl: &glow::Context) -> Result<Self, String> {
        unsafe {
            let program = gl.create_program()?;
            let sources = [
                (
                    glow::VERTEX_SHADER,
                    r#"#version 330 core
out vec2 uv;
void main(){vec2 p=vec2((gl_VertexID<<1)&2,gl_VertexID&2);uv=vec2(p.x,1.0-p.y);gl_Position=vec4(p*2.0-1.0,0.0,1.0);}
"#,
                ),
                (
                    glow::FRAGMENT_SHADER,
                    r#"#version 330 core
in vec2 uv;out vec4 color;uniform sampler2D planeY;uniform sampler2D planeU;uniform sampler2D planeV;
uniform vec3 offset;uniform vec3 coeffR;uniform vec3 coeffG;uniform vec3 coeffB;
void main(){vec3 yuv=vec3(texture(planeY,uv).r,texture(planeU,uv).r,texture(planeV,uv).r)-offset;
color=vec4(clamp(vec3(dot(coeffR,yuv),dot(coeffG,yuv),dot(coeffB,yuv)),0.0,1.0),1.0);}
"#,
                ),
            ];
            for (kind, source) in sources {
                let shader = gl.create_shader(kind)?;
                gl.shader_source(shader, source);
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    let error = gl.get_shader_info_log(shader);
                    gl.delete_shader(shader);
                    gl.delete_program(program);
                    return Err(error);
                }
                gl.attach_shader(program, shader);
                gl.delete_shader(shader);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                let error = gl.get_program_info_log(program);
                gl.delete_program(program);
                return Err(error);
            }
            let vao = gl.create_vertex_array()?;
            let textures = [
                gl.create_texture()?,
                gl.create_texture()?,
                gl.create_texture()?,
            ];
            Ok(Self {
                program,
                vao,
                textures,
                size: [0, 0],
                last: 0,
            })
        }
    }
    fn paint(&mut self, gl: &glow::Context, frame: &Decoded) {
        unsafe {
            let pixels = &frame.pixels;
            let width = pixels.width();
            let height = pixels.height();
            gl.use_program(Some(self.program));
            gl.bind_vertex_array(Some(self.vao));
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            for (index, plane) in [pixels.y(), pixels.u(), pixels.v()].into_iter().enumerate() {
                gl.active_texture(glow::TEXTURE0 + index as u32);
                gl.bind_texture(glow::TEXTURE_2D, Some(self.textures[index]));
                let (w, h) = if index == 0 {
                    (width, height)
                } else {
                    (width / 2, height / 2)
                };
                if self.size != [width, height] {
                    gl.tex_parameter_i32(
                        glow::TEXTURE_2D,
                        glow::TEXTURE_MIN_FILTER,
                        glow::LINEAR as i32,
                    );
                    gl.tex_parameter_i32(
                        glow::TEXTURE_2D,
                        glow::TEXTURE_MAG_FILTER,
                        glow::LINEAR as i32,
                    );
                    gl.tex_parameter_i32(
                        glow::TEXTURE_2D,
                        glow::TEXTURE_WRAP_S,
                        glow::CLAMP_TO_EDGE as i32,
                    );
                    gl.tex_parameter_i32(
                        glow::TEXTURE_2D,
                        glow::TEXTURE_WRAP_T,
                        glow::CLAMP_TO_EDGE as i32,
                    );
                    gl.tex_image_2d(
                        glow::TEXTURE_2D,
                        0,
                        glow::R8 as i32,
                        w as i32,
                        h as i32,
                        0,
                        glow::RED,
                        glow::UNSIGNED_BYTE,
                        glow::PixelUnpackData::Slice(Some(plane)),
                    );
                } else if self.last != frame.id {
                    gl.tex_sub_image_2d(
                        glow::TEXTURE_2D,
                        0,
                        0,
                        0,
                        w as i32,
                        h as i32,
                        glow::RED,
                        glow::UNSIGNED_BYTE,
                        glow::PixelUnpackData::Slice(Some(plane)),
                    );
                }
                gl.uniform_1_i32(
                    gl.get_uniform_location(self.program, ["planeY", "planeU", "planeV"][index])
                        .as_ref(),
                    index as i32,
                );
            }
            self.size = [width, height];
            self.last = frame.id;
            let color = pixels
                .color()
                .unwrap_or_else(|| moq_video::Color::infer(pixels.size()));
            let full = matches!(
                color,
                moq_video::Color::Bt601Full | moq_video::Color::Bt709Full
            );
            let hd = !matches!(
                color,
                moq_video::Color::Bt601Full | moq_video::Color::Bt601Limited
            );
            let (kr, kb) = if hd {
                (0.2126f32, 0.0722f32)
            } else {
                (0.299f32, 0.114f32)
            };
            let kg = 1.0 - kr - kb;
            let y = if full { 1.0 } else { 255.0 / 219.0 };
            let chroma = if full { 1.0 } else { 255.0 / 224.0 };
            gl.uniform_3_f32(
                gl.get_uniform_location(self.program, "offset").as_ref(),
                if full { 0.0 } else { 16.0 / 255.0 },
                128.0 / 255.0,
                128.0 / 255.0,
            );
            gl.uniform_3_f32(
                gl.get_uniform_location(self.program, "coeffR").as_ref(),
                y,
                0.0,
                2.0 * (1.0 - kr) * chroma,
            );
            gl.uniform_3_f32(
                gl.get_uniform_location(self.program, "coeffG").as_ref(),
                y,
                -2.0 * kb * (1.0 - kb) / kg * chroma,
                -2.0 * kr * (1.0 - kr) / kg * chroma,
            );
            gl.uniform_3_f32(
                gl.get_uniform_location(self.program, "coeffB").as_ref(),
                y,
                2.0 * (1.0 - kb) * chroma,
                0.0,
            );
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            gl.bind_vertex_array(None);
            gl.use_program(None);
            gl.active_texture(glow::TEXTURE0);
        }
    }
}
