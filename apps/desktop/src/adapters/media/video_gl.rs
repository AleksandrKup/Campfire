use crate::media::video::DecodedVideoFrame;
use eframe::{
    egui,
    glow::{self, HasContext},
};
#[cfg(windows)]
use moq_video::Color;
use moq_video::{I420, Surface};
use std::sync::{Arc, Mutex};

#[cfg(windows)]
mod d3d11;
mod presentation;
pub(crate) use presentation::VideoPresentation;
#[cfg(all(test, windows))]
mod resource_soak;
#[cfg(all(test, windows))]
mod tests;
#[cfg(test)]
pub(crate) mod timing_fixture;

#[derive(Clone, Default)]
struct Renderer {
    state: Arc<Mutex<RendererState>>,
    stats: Option<Arc<crate::media::video::StreamStatistics>>,
}

#[derive(Default)]
struct RendererState {
    resources: Option<Resources>,
    destroyed: bool,
}

#[derive(Default)]
struct PaintOutcome {
    frame_id: Option<u64>,
    pending: bool,
}

struct Resources {
    program: glow::Program,
    vertex_array: glow::VertexArray,
    textures: [glow::Texture; 3],
    size: [u32; 2],
    last: u64,
    #[cfg(windows)]
    native: Option<d3d11::NativePresenter>,
    #[cfg(windows)]
    use_native: bool,
    #[cfg(not(windows))]
    downloaded: Option<(u64, I420)>,
    #[cfg(test)]
    render_timing: timing_fixture::RendererTiming,
}
impl Renderer {
    fn with_statistics(stats: Arc<crate::media::video::StreamStatistics>) -> Self {
        Self {
            stats: Some(stats),
            ..Default::default()
        }
    }
    #[cfg(all(test, windows))]
    fn presented_on_gpu(&self, frame_id: u64) -> bool {
        self.state
            .lock()
            .unwrap()
            .resources
            .as_ref()
            .and_then(|resources| resources.native.as_ref())
            .is_some_and(|presenter| presenter.presents(frame_id))
    }

    fn show_fitted(
        &self,
        interface: &mut egui::Ui,
        frame: Arc<DecodedVideoFrame>,
        bounds: egui::Rect,
    ) {
        if !bounds.is_positive() {
            return;
        }
        let native_size = egui::vec2(frame.surface.width() as f32, frame.surface.height() as f32);
        let scale = (bounds.width() / native_size.x).min(bounds.height() / native_size.y);
        let area = egui::Rect::from_center_size(bounds.center(), native_size * scale);
        interface.scope_builder(egui::UiBuilder::new().max_rect(area), |interface| {
            self.show(interface, frame, area.size());
        });
    }

    fn show(&self, interface: &mut egui::Ui, frame: Arc<DecodedVideoFrame>, size: egui::Vec2) {
        let (rect, _) = interface.allocate_exact_size(size, egui::Sense::hover());
        let state = self.state.clone();
        let stats = self.stats.clone();
        let context = interface.ctx().clone();
        let viewport = context.viewport_id();
        interface.painter().add(egui::PaintCallback {
            rect,
            callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |_info, painter| {
                let graphics_context = painter.gl();
                let Ok(mut state) = state.lock() else {
                    return;
                };
                if state.destroyed {
                    return;
                }
                if state.resources.is_none() {
                    match Resources::new(graphics_context) {
                        Ok(resources) => state.resources = Some(resources),
                        Err(error) => {
                            eprintln!("video renderer: {error}");
                            return;
                        }
                    }
                }
                if let Some(resources) = state.resources.as_mut() {
                    let painted = resources.paint(graphics_context, &frame);
                    if let (Some(frame_id), Some(stats)) = (painted.frame_id, &stats) {
                        stats.record_draw(frame_id);
                    }
                    if painted.pending {
                        context.request_repaint_after_for(
                            std::time::Duration::from_millis(4),
                            viewport,
                        );
                    }
                }
            })),
        });
    }
    fn destroy(&mut self, graphics_context: &glow::Context) {
        let mut state = self.state.lock().unwrap();
        state.destroyed = true;
        if let Some(resources) = state.resources.take() {
            resources.destroy(graphics_context);
        }
    }
}
impl Resources {
    fn new(graphics_context: &glow::Context) -> Result<Self, String> {
        Self::with_texture_allocator(graphics_context, || unsafe {
            graphics_context.create_texture()
        })
    }

    fn with_texture_allocator(
        graphics_context: &glow::Context,
        mut create_texture: impl FnMut() -> Result<glow::Texture, String>,
    ) -> Result<Self, String> {
        unsafe {
            let program = graphics_context.create_program()?;
            let mut vertex_array = None;
            let mut textures = [None; 3];
            let result = (|| {
                let sources = [
                    (
                        glow::VERTEX_SHADER,
                        include_str!(concat!(
                            env!("CARGO_MANIFEST_DIR"),
                            "/../../assets/shaders/video.vert"
                        )),
                    ),
                    (
                        glow::FRAGMENT_SHADER,
                        include_str!(concat!(
                            env!("CARGO_MANIFEST_DIR"),
                            "/../../assets/shaders/video.frag"
                        )),
                    ),
                ];
                for (kind, source) in sources {
                    let shader = graphics_context.create_shader(kind)?;
                    graphics_context.shader_source(shader, source);
                    graphics_context.compile_shader(shader);
                    if !graphics_context.get_shader_compile_status(shader) {
                        let error = graphics_context.get_shader_info_log(shader);
                        graphics_context.delete_shader(shader);
                        return Err(error);
                    }
                    graphics_context.attach_shader(program, shader);
                    graphics_context.delete_shader(shader);
                }
                graphics_context.link_program(program);
                if !graphics_context.get_program_link_status(program) {
                    let error = graphics_context.get_program_info_log(program);
                    return Err(error);
                }
                let array = graphics_context.create_vertex_array()?;
                vertex_array = Some(array);
                for plane in &mut textures {
                    *plane = Some(create_texture()?);
                }
                Ok(Self {
                    program,
                    vertex_array: array,
                    textures: textures
                        .map(|plane| plane.expect("All plane textures were allocated")),
                    size: [0, 0],
                    last: 0,
                    #[cfg(windows)]
                    native: None,
                    #[cfg(windows)]
                    use_native: true,
                    #[cfg(not(windows))]
                    downloaded: None,
                    #[cfg(test)]
                    render_timing: timing_fixture::RendererTiming::default(),
                })
            })();
            if result.is_err() {
                for texture in textures.into_iter().flatten() {
                    graphics_context.delete_texture(texture);
                }
                if let Some(array) = vertex_array {
                    graphics_context.delete_vertex_array(array);
                }
                graphics_context.delete_program(program);
            }
            result
        }
    }
    fn paint(
        &mut self,
        graphics_context: &glow::Context,
        frame: &DecodedVideoFrame,
    ) -> PaintOutcome {
        #[cfg(windows)]
        if let Some(surface) = frame.surface.native()
            && self.use_native
        {
            let color = frame
                .surface
                .color()
                .unwrap_or_else(|| Color::infer(frame.size()));
            match self.paint_native(graphics_context, surface, color, frame.id) {
                Ok(painted) => {
                    #[cfg(test)]
                    if let Some(frame_id) = painted.frame_id {
                        self.render_timing.record_draw(
                            frame_id,
                            frame.surface.width(),
                            frame.surface.height(),
                        );
                    }
                    return painted;
                }
                Err(error) => {
                    self.use_native = false;
                    if let Some(native) = self.native.take() {
                        native.destroy(graphics_context);
                    }
                    eprintln!("video texture interop unavailable: {error:#}");
                }
            }
        }
        if let crate::media::video::Picture::Local(Surface::I420(pixels)) = &frame.surface {
            #[cfg(not(windows))]
            {
                self.downloaded = None;
            }
            #[cfg(windows)]
            if let Some(native) = self.native.take() {
                native.destroy(graphics_context);
            }
            self.paint_planes(graphics_context, pixels, frame.id);
            return PaintOutcome {
                frame_id: Some(frame.id),
                pending: false,
            };
        }
        frame.request_cpu_presentation();
        // The decoder performs GPU readback on its worker when requested.
        // Never map a D3D11 staging texture in the window's paint callback.
        #[cfg(not(windows))]
        {
            if self
                .downloaded
                .as_ref()
                .is_none_or(|(id, _)| *id != frame.id)
            {
                match frame.surface.to_i420() {
                    Ok(pixels) => self.downloaded = Some((frame.id, pixels.into_owned())),
                    Err(error) => {
                        eprintln!("video texture download: {error}");
                        return PaintOutcome::default();
                    }
                }
            }
            if let Some((id, pixels)) = self.downloaded.take() {
                self.paint_planes(graphics_context, &pixels, id);
                self.downloaded = Some((id, pixels));
                return PaintOutcome {
                    frame_id: Some(id),
                    pending: false,
                };
            }
        }
        PaintOutcome::default()
    }

    fn destroy(self, graphics_context: &glow::Context) {
        #[cfg(windows)]
        if let Some(native) = self.native {
            native.destroy(graphics_context);
        }
        unsafe {
            graphics_context.delete_program(self.program);
            graphics_context.delete_vertex_array(self.vertex_array);
            for texture in self.textures {
                graphics_context.delete_texture(texture);
            }
        }
    }

    #[cfg(windows)]
    fn paint_native(
        &mut self,
        graphics_context: &glow::Context,
        surface: &dyn crate::media::codec_process::NativePicture,
        color: Color,
        frame_id: u64,
    ) -> anyhow::Result<PaintOutcome> {
        if self
            .native
            .as_ref()
            .is_none_or(|native| !native.matches(surface))
        {
            if let Some(native) = self.native.take() {
                native.destroy(graphics_context);
            }
            self.native = Some(d3d11::NativePresenter::new(graphics_context, surface)?);
        }
        let program = self.program;
        let vertex_array = self.vertex_array;
        self.native
            .as_mut()
            .unwrap()
            .draw(surface, color, frame_id, |texture| unsafe {
                graphics_context.use_program(Some(program));
                graphics_context.bind_vertex_array(Some(vertex_array));
                graphics_context.uniform_1_i32(
                    graphics_context
                        .get_uniform_location(program, "packedRgb")
                        .as_ref(),
                    1,
                );
                graphics_context.uniform_1_i32(
                    graphics_context
                        .get_uniform_location(program, "planeY")
                        .as_ref(),
                    0,
                );
                graphics_context.active_texture(glow::TEXTURE0);
                graphics_context.bind_texture(glow::TEXTURE_2D, Some(texture));
                graphics_context.draw_arrays(glow::TRIANGLES, 0, 3);
                graphics_context.bind_texture(glow::TEXTURE_2D, None);
                graphics_context.bind_vertex_array(None);
                graphics_context.use_program(None);
            })
    }

    fn paint_planes(&mut self, graphics_context: &glow::Context, pixels: &I420, frame_id: u64) {
        unsafe {
            let width = pixels.width();
            let height = pixels.height();
            graphics_context.use_program(Some(self.program));
            graphics_context.bind_vertex_array(Some(self.vertex_array));
            graphics_context.uniform_1_i32(
                graphics_context
                    .get_uniform_location(self.program, "packedRgb")
                    .as_ref(),
                0,
            );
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
                } else if self.last != frame_id {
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
            self.last = frame_id;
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
        #[cfg(test)]
        self.render_timing
            .record_draw(frame_id, pixels.width(), pixels.height());
    }
}
