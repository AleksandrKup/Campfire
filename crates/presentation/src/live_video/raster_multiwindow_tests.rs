//! Two window renderers share an Engine in the real Iced compositor. Their
//! independent image workers must not accumulate obsolete video or avatar uploads.
use super::*;
use iced::{
    Length,
    widget::{column, container, image, row, text},
};
use iced_wgpu::{Engine, graphics, wgpu};
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Default)]
struct Notifications {
    redraws: AtomicUsize,
    layouts: AtomicUsize,
}

struct Notifier(Arc<Notifications>);

impl graphics::shell::Notifier for Notifier {
    fn request_redraw(&self) {
        self.0.redraws.fetch_add(1, Ordering::Relaxed);
    }

    fn invalidate_layout(&self) {
        self.0.layouts.fetch_add(1, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy, Debug)]
struct Resources {
    textures: usize,
    buffers: usize,
    bind_groups: usize,
}

impl Resources {
    fn read(instance: &wgpu::Instance) -> Self {
        let report = instance
            .generate_report()
            .expect("Native wgpu resource report");
        Self {
            textures: report.hub.textures.num_kept_from_user,
            buffers: report.hub.buffers.num_kept_from_user,
            bind_groups: report.hub.bind_groups.num_kept_from_user,
        }
    }

    fn assert_bounded_by(self, warmed: Self) {
        // A pending upload and its retired predecessor can overlap. This small
        // allowance is independent of frame count and repeated overlay windows.
        assert!(
            self.textures <= warmed.textures + 4,
            "Texture growth: {warmed:?} -> {self:?}"
        );
        assert!(
            self.buffers <= warmed.buffers + 12,
            "Buffer growth: {warmed:?} -> {self:?}"
        );
        assert!(
            self.bind_groups <= warmed.bind_groups + 8,
            "Bind-group growth: {warmed:?} -> {self:?}"
        );
    }
}

fn engine() -> (wgpu::Instance, wgpu::Device, Engine, Arc<Notifications>) {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY),
        flags: wgpu::InstanceFlags::empty(),
        ..Default::default()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: false,
        compatible_surface: None,
    }))
    .expect("A GPU adapter is required for this opt-in test");
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("Campfire video and overlay test"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits {
            max_bind_groups: 2,
            ..Default::default()
        },
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        trace: wgpu::Trace::Off,
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
    }))
    .expect("GPU device creation");
    let notifications = Arc::new(Notifications::default());
    let engine = Engine::new(
        &adapter,
        device.clone(),
        queue,
        if graphics::color::GAMMA_CORRECTION {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        },
        Some(graphics::Antialiasing::MSAAx4),
        graphics::Shell::new(Notifier(notifications.clone())),
    );
    (instance, device, engine, notifications)
}

fn renderer(engine: &Engine) -> Renderer {
    Renderer::Primary(iced_wgpu::Renderer::new(
        engine.clone(),
        Font::DEFAULT,
        16.into(),
    ))
}

struct Overlay {
    renderer: Renderer,
    tree: Option<Tree>,
}

impl Overlay {
    fn draw(&mut self, avatars: &[image::Handle], speaking: usize) {
        let mut members = column![text("Campfire / General").size(14)].spacing(4);
        for (index, avatar) in avatars.iter().enumerate() {
            let color = if index == speaking {
                Color::from_rgb8(123, 197, 170)
            } else {
                Color::WHITE
            };
            members = members.push(
                row![
                    container(image(avatar.clone()).width(24).height(24))
                        .padding(2)
                        .style(move |_| container::Style {
                            border: iced::Border {
                                color,
                                width: 1.5,
                                radius: 14.0.into()
                            },
                            ..Default::default()
                        }),
                    text(format!("Participant {index}")).color(color)
                ]
                .spacing(8)
                .align_y(iced::Alignment::Center),
            );
        }
        let mut content: Element<'_, ()> = container(members)
            .padding(12)
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
        let tree = self
            .tree
            .get_or_insert_with(|| Tree::new(content.as_widget()));
        tree.diff(content.as_widget());
        let size = Size::new(280.0, 180.0);
        let viewport = Rectangle::with_size(size);
        let node = content.as_widget_mut().layout(
            tree,
            &self.renderer,
            &layout::Limits::new(Size::ZERO, size),
        );
        iced::advanced::Renderer::reset(&mut self.renderer, viewport);
        content.as_widget().draw(
            tree,
            &mut self.renderer,
            &Theme::Dark,
            &renderer::Style {
                text_color: Color::WHITE,
            },
            Layout::new(&node),
            mouse::Cursor::Unavailable,
            &viewport,
        );
        let pixels = self
            .renderer
            .screenshot(Size::new(280, 180), 1.0, Color::BLACK);
        // The middle of the first stable avatar must survive redraws and each
        // reopened renderer. This also verifies actual GPU image submission.
        let center = (48 * 280 + 26) * 4;
        assert!(
            pixels[center..center + 3].iter().any(|&value| value > 100),
            "Overlay avatar was not drawn"
        );
    }
}

#[test]
#[ignore = "Explicit shared-Engine GPU soak: 2,000 4K frames and 20 overlay lifetimes"]
fn video_and_avatar_overlay_share_gpu_without_growing_or_invalidating_layout() {
    let (instance, device, engine, notifications) = engine();
    let baseline = Resources::read(&instance);
    let mut main = renderer(&engine);
    let avatars: Vec<_> = (0..3)
        .map(|index| {
            image::Handle::from_rgba(
                128,
                128,
                [220 - index * 30, 180, 130, 255].repeat(128 * 128),
            )
        })
        .collect();
    let mut overlay: Option<Overlay> = None;
    let mut warmed = None;
    let mut closed = 0;
    exercise_renderer_with_paint_hook(&mut main, 3840, 2160, 2_000, |frame, ready| {
        overlay
            .get_or_insert_with(|| Overlay {
                renderer: renderer(&engine),
                tree: None,
            })
            .draw(&avatars, frame as usize % 3);
        if ready && frame % 100 == 0 {
            // End this renderer and its upload worker while the main window
            // keeps displaying video, exactly as closing the overlay does.
            closed += 1;
        } else {
            return;
        }
        drop(overlay.take());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let active = Resources::read(&instance);
        if let Some(warmed) = warmed {
            active.assert_bounded_by(warmed);
        } else {
            warmed = Some(active);
        }
        eprintln!(
            "video + overlay: pid={}, frames={frame}/2000, closed={closed}/20, {active:?}",
            std::process::id()
        );
    });
    drop(overlay.take());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    assert_eq!(closed, 20);
    assert_eq!(
        notifications.layouts.load(Ordering::Relaxed),
        0,
        "Video uploads must never invalidate every window layout"
    );
    assert!(notifications.redraws.load(Ordering::Relaxed) >= 2_000);
    drop(main);
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let released = Resources::read(&instance);
    eprintln!(
        "video + overlay released: pid={}, {released:?}, baseline={baseline:?}",
        std::process::id()
    );
    released.assert_bounded_by(baseline);
}
