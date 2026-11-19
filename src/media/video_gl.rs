use crate::media::video::DecodedVideoFrame;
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
    vertex_array: glow::VertexArray,
    textures: [glow::Texture; 3],
    size: [u32; 2],
    last: u64,
}
impl Renderer {
    pub fn show(&self, interface: &mut egui::Ui, frame: Arc<DecodedVideoFrame>, size: egui::Vec2) {
        let (rect, _) = interface.allocate_exact_size(size, egui::Sense::hover());
        let state = self.resources.clone();
        interface.painter().add(egui::PaintCallback {
            rect,
            callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |_info, painter| {
                let graphics_context = painter.gl();
                let Ok(mut state) = state.lock() else {
                    return;
                };
                if state.is_none() {
                    match Resources::new(graphics_context) {
                        Ok(resources) => *state = Some(resources),
                        Err(error) => {
                            eprintln!("video renderer: {error}");
                            return;
                        }
                    }
                }
                if let Some(resources) = state.as_mut() {
                    resources.paint(graphics_context, &frame);
                }
            })),
        });
    }
    pub fn destroy(&mut self, graphics_context: &glow::Context) {
        if let Some(resources) = self.resources.lock().unwrap().take() {
            unsafe {
                graphics_context.delete_program(resources.program);
                graphics_context.delete_vertex_array(resources.vertex_array);
                for texture in resources.textures {
                    graphics_context.delete_texture(texture);
                }
            }
        }
    }
}
impl Resources {
    fn new(graphics_context: &glow::Context) -> Result<Self, String> {
        unsafe {
            let program = graphics_context.create_program()?;
            let sources = [
                (
                    glow::VERTEX_SHADER,
                    include_str!("../../assets/shaders/video.vert"),
                ),
                (
                    glow::FRAGMENT_SHADER,
                    include_str!("../../assets/shaders/video.frag"),
                ),
            ];
            for (kind, source) in sources {
                let shader = graphics_context.create_shader(kind)?;
                graphics_context.shader_source(shader, source);
                graphics_context.compile_shader(shader);
                if !graphics_context.get_shader_compile_status(shader) {
                    let error = graphics_context.get_shader_info_log(shader);
                    graphics_context.delete_shader(shader);
                    graphics_context.delete_program(program);
                    return Err(error);
                }
                graphics_context.attach_shader(program, shader);
                graphics_context.delete_shader(shader);
            }
            graphics_context.link_program(program);
            if !graphics_context.get_program_link_status(program) {
                let error = graphics_context.get_program_info_log(program);
                graphics_context.delete_program(program);
                return Err(error);
            }
            let vertex_array = graphics_context.create_vertex_array()?;
            let textures = [
                graphics_context.create_texture()?,
                graphics_context.create_texture()?,
                graphics_context.create_texture()?,
            ];
            Ok(Self {
                program,
                vertex_array,
                textures,
                size: [0, 0],
                last: 0,
            })
        }
    }
    fn paint(&mut self, graphics_context: &glow::Context, frame: &DecodedVideoFrame) {
        unsafe {
            let pixels = &frame.pixels;
            let width = pixels.width();
            let height = pixels.height();
            graphics_context.use_program(Some(self.program));
            graphics_context.bind_vertex_array(Some(self.vertex_array));
            graphics_context.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            for (index, plane) in [pixels.y(), pixels.u(), pixels.v()].into_iter().enumerate() {
                graphics_context.active_texture(glow::TEXTURE0 + index as u32);
                graphics_context.bind_texture(glow::TEXTURE_2D, Some(self.textures[index]));
                let (plane_width, plane_height) = if index == 0 {
                    (width, height)
                } else {
                    (width / 2, height / 2)
                };
                if self.size != [width, height] {
                    graphics_context.tex_parameter_i32(
                        glow::TEXTURE_2D,
                        glow::TEXTURE_MIN_FILTER,
                        glow::LINEAR as i32,
                    );
                    graphics_context.tex_parameter_i32(
                        glow::TEXTURE_2D,
                        glow::TEXTURE_MAG_FILTER,
                        glow::LINEAR as i32,
                    );
                    graphics_context.tex_parameter_i32(
                        glow::TEXTURE_2D,
                        glow::TEXTURE_WRAP_S,
                        glow::CLAMP_TO_EDGE as i32,
                    );
                    graphics_context.tex_parameter_i32(
                        glow::TEXTURE_2D,
                        glow::TEXTURE_WRAP_T,
                        glow::CLAMP_TO_EDGE as i32,
                    );
                    graphics_context.tex_image_2d(
                        glow::TEXTURE_2D,
                        0,
                        glow::R8 as i32,
                        plane_width as i32,
                        plane_height as i32,
                        0,
                        glow::RED,
                        glow::UNSIGNED_BYTE,
                        glow::PixelUnpackData::Slice(Some(plane)),
                    );
                } else if self.last != frame.id {
                    graphics_context.tex_sub_image_2d(
                        glow::TEXTURE_2D,
                        0,
                        0,
                        0,
                        plane_width as i32,
                        plane_height as i32,
                        glow::RED,
                        glow::UNSIGNED_BYTE,
                        glow::PixelUnpackData::Slice(Some(plane)),
                    );
                }
                graphics_context.uniform_1_i32(
                    graphics_context
                        .get_uniform_location(self.program, ["planeY", "planeU", "planeV"][index])
                        .as_ref(),
                    index as i32,
                );
            }
            self.size = [width, height];
            self.last = frame.id;
            let color = pixels
                .color()
                .unwrap_or_else(|| moq_video::Color::infer(pixels.size()));
            let full_range = matches!(
                color,
                moq_video::Color::Bt601Full | moq_video::Color::Bt709Full
            );
            let uses_bt709 = !matches!(
                color,
                moq_video::Color::Bt601Full | moq_video::Color::Bt601Limited
            );
            let (red_luma_weight, blue_luma_weight) = if uses_bt709 {
                (0.2126f32, 0.0722f32)
            } else {
                (0.299f32, 0.114f32)
            };
            let green_luma_weight = 1.0 - red_luma_weight - blue_luma_weight;
            let luma_scale = if full_range { 1.0 } else { 255.0 / 219.0 };
            let chroma = if full_range { 1.0 } else { 255.0 / 224.0 };
            graphics_context.uniform_3_f32(
                graphics_context
                    .get_uniform_location(self.program, "offset")
                    .as_ref(),
                if full_range { 0.0 } else { 16.0 / 255.0 },
                128.0 / 255.0,
                128.0 / 255.0,
            );
            graphics_context.uniform_3_f32(
                graphics_context
                    .get_uniform_location(self.program, "coeffR")
                    .as_ref(),
                luma_scale,
                0.0,
                2.0 * (1.0 - red_luma_weight) * chroma,
            );
            graphics_context.uniform_3_f32(
                graphics_context
                    .get_uniform_location(self.program, "coeffG")
                    .as_ref(),
                luma_scale,
                -2.0 * blue_luma_weight * (1.0 - blue_luma_weight) / green_luma_weight * chroma,
                -2.0 * red_luma_weight * (1.0 - red_luma_weight) / green_luma_weight * chroma,
            );
            graphics_context.uniform_3_f32(
                graphics_context
                    .get_uniform_location(self.program, "coeffB")
                    .as_ref(),
                luma_scale,
                2.0 * (1.0 - blue_luma_weight) * chroma,
                0.0,
            );
            graphics_context.draw_arrays(glow::TRIANGLES, 0, 3);
            graphics_context.bind_vertex_array(None);
            graphics_context.use_program(None);
            graphics_context.active_texture(glow::TEXTURE0);
        }
    }
}
