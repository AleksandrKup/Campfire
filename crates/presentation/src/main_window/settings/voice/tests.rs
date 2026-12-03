use super::*;
use campfire_application::{
    profile::{Language, preferences::TalkShortcut},
    session::QueueUnavailable,
    voice::settings::{CaptureEffects, InputProcessing, MicrophoneLevel, ScanError},
};
use iced::{
    Event, Font, Point, Rectangle, Size,
    advanced::{Layout, Shell, clipboard, layout, widget::Tree},
    mouse,
};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct RecordingWorkspace {
    saved: Option<Preferences>,
    monitor_processing: Arc<Mutex<Vec<InputProcessing>>>,
}

struct Monitor(Arc<Mutex<Vec<InputProcessing>>>);

impl MicrophoneMonitor for Monitor {
    fn state(&self) -> MonitorState {
        MonitorState::Listening(MicrophoneLevel::default())
    }

    fn set_processing(&self, processing: InputProcessing) {
        self.0.lock().unwrap().push(processing);
    }
}

impl Workspace for RecordingWorkspace {
    fn input_level(&self) -> MicrophoneLevel {
        MicrophoneLevel::default()
    }
    fn check_microphone(
        &self,
        draft: &Preferences,
    ) -> Result<Box<dyn MicrophoneMonitor>, QueueUnavailable> {
        self.monitor_processing
            .lock()
            .unwrap()
            .push(draft.effective_processing());
        Ok(Box::new(Monitor(self.monitor_processing.clone())))
    }
    fn refresh_devices(&mut self) -> Result<(), ScanError> {
        Ok(())
    }
    fn poll_devices(&mut self) -> Option<Result<AudioDevices, ScanError>> {
        None
    }
    fn save_voice_preferences(&mut self, preferences: Preferences) -> Result<(), QueueUnavailable> {
        self.saved = Some(preferences);
        Ok(())
    }
    fn poll_voice_preferences_save(&mut self) -> Option<Result<(), SaveError>> {
        Some(Ok(()))
    }
}

fn panel(language: Language) -> Panel {
    Panel::new(
        Preferences {
            input_device: String::new(),
            output_device: String::new(),
            processing: InputProcessing {
                gain_percent: 100,
                echo_cancellation: false,
                effects: CaptureEffects::default(),
                activation: VoiceActivation::default(),
            },
            push_to_talk: false,
            shortcut: TalkShortcut::default(),
        },
        crate::localization::main_window_copy(language)
            .settings
            .voice,
    )
}

#[test]
fn noise_controls_preserve_choices_when_disabled_and_only_save_on_request() {
    let mut panel = panel(Language::English);
    let mut workspace = RecordingWorkspace::default();
    panel.update(
        &mut workspace,
        Message::NoiseAlgorithm(NoiseSuppressionAlgorithm::RnNoise),
    );
    panel.update(&mut workspace, Message::NoiseStrength(70));
    assert_eq!(
        panel.draft.processing.effects.noise_suppression,
        NoiseSuppression::default()
    );
    panel.update(&mut workspace, Message::NoiseEnabled(true));
    panel.update(
        &mut workspace,
        Message::NoiseAlgorithm(NoiseSuppressionAlgorithm::DeepFilterNet),
    );
    panel.update(&mut workspace, Message::NoiseStrength(74));
    panel.update(&mut workspace, Message::NoiseEnabled(false));
    let expected = NoiseSuppression {
        enabled: false,
        algorithm: NoiseSuppressionAlgorithm::DeepFilterNet,
        strength_percent: 74,
    };
    assert_eq!(panel.draft.processing.effects.noise_suppression, expected);
    assert!(workspace.saved.is_none());
    panel.update(&mut workspace, Message::Save);
    assert_eq!(
        workspace
            .saved
            .as_ref()
            .unwrap()
            .processing
            .effects
            .noise_suppression,
        expected
    );
    panel.poll(&mut workspace, true);
    panel.update(&mut workspace, Message::NoiseEnabled(true));
    panel.update(&mut workspace, Message::NoiseStrength(0));
    assert!(panel.draft.processing.effects.noise_suppression.is_active());
    panel.close();
    assert_eq!(panel.draft.processing.effects.noise_suppression, expected);
}

#[test]
fn noise_changes_reach_the_private_monitor_without_persisting_the_draft() {
    let mut panel = panel(Language::English);
    let mut workspace = RecordingWorkspace::default();
    panel.update(&mut workspace, Message::ToggleMonitor);
    panel.update(&mut workspace, Message::NoiseEnabled(true));
    panel.update(
        &mut workspace,
        Message::NoiseAlgorithm(NoiseSuppressionAlgorithm::RnNoise),
    );
    panel.update(&mut workspace, Message::NoiseStrength(55));
    panel.update(&mut workspace, Message::NoiseEnabled(false));
    let observed = workspace.monitor_processing.lock().unwrap();
    assert_eq!(observed.len(), 5);
    assert_eq!(
        observed[3].effects.noise_suppression,
        NoiseSuppression {
            enabled: true,
            algorithm: NoiseSuppressionAlgorithm::RnNoise,
            strength_percent: 55,
        }
    );
    assert!(!observed[4].effects.noise_suppression.is_active());
    assert!(workspace.saved.is_none());
}

fn renderer() -> iced::Renderer {
    iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, 16.into()))
}

#[test]
fn disabled_noise_control_does_not_handle_pointer_events() {
    for disabled in [true, false] {
        let mut element = disabled::when(
            disabled,
            slider(0..=100, 50u8, Message::NoiseStrength).into(),
        );
        let mut tree = Tree::new(element.as_widget());
        let renderer = renderer();
        let size = Size::new(280.0, 40.0);
        let node = element.as_widget_mut().layout(
            &mut tree,
            &renderer,
            &layout::Limits::new(Size::ZERO, size),
        );
        let mut messages = Vec::new();
        let mut shell = Shell::new(&mut messages);
        element.as_widget_mut().update(
            &mut tree,
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            Layout::new(&node),
            mouse::Cursor::Available(Point::new(80.0, 8.0)),
            &renderer,
            &mut clipboard::Null,
            &mut shell,
            &Rectangle::with_size(size),
        );
        assert_eq!(messages.is_empty(), disabled);
    }
}

#[test]
fn noise_group_fits_narrow_settings_in_both_languages() {
    for language in [Language::Russian, Language::English] {
        for enabled in [false, true] {
            let mut panel = panel(language);
            panel.draft.processing.effects.noise_suppression.enabled = enabled;
            for width in [280.0, 360.0, 600.0] {
                let mut element = panel.noise_controls(true);
                let mut tree = Tree::new(element.as_widget());
                let node = element.as_widget_mut().layout(
                    &mut tree,
                    &renderer(),
                    &layout::Limits::new(Size::ZERO, Size::new(width, 600.0)),
                );
                fn check_bounds(layout: Layout<'_>, width: f32) {
                    let bounds = layout.bounds();
                    assert!(
                        bounds.x >= -0.5 && bounds.x + bounds.width <= width + 0.5,
                        "{width}: {bounds:?}"
                    );
                    for child in layout.children() {
                        check_bounds(child, width);
                    }
                }
                check_bounds(Layout::new(&node), width);
                assert!(node.size().height <= 300.0);
            }
        }
    }
}

#[test]
#[ignore = "Opt-in software-only rendering of noise controls; writes RGBA fixtures beside the fixed test runner"]
fn export_noise_controls_visual_fixtures() -> std::io::Result<()> {
    use iced::advanced::renderer::{self, Headless};

    let executable = std::env::current_exe()?;
    let slot = executable.parent().expect("fixed test runner directory");
    assert!(matches!(
        slot.file_name().and_then(|name| name.to_str()),
        Some("slot-1" | "slot-2")
    ));
    let profile =
        std::env::var("CAMPFIRE_TEST_PROFILE").unwrap_or_else(|_| "noise-integration".to_owned());
    assert!(!profile.is_empty());
    assert!(
        profile
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    );
    let directory = slot
        .join("DataCampfire")
        .join("Profiles")
        .join(profile)
        .join("noise-controls");
    std::fs::create_dir_all(&directory)?;

    appearance::configure_system_fonts();
    for (language, locale) in [(Language::Russian, "ru"), (Language::English, "en")] {
        for (name, enabled, algorithm, strength_percent) in [
            ("off", false, NoiseSuppressionAlgorithm::WebRtc, 100),
            ("rnnoise", true, NoiseSuppressionAlgorithm::RnNoise, 80),
            (
                "deepfilter",
                true,
                NoiseSuppressionAlgorithm::DeepFilterNet,
                60,
            ),
        ] {
            let mut panel = panel(language);
            panel.draft.processing.effects.noise_suppression = NoiseSuppression {
                enabled,
                algorithm,
                strength_percent,
            };
            let mut renderer = renderer();
            let size = Size::new(480.0, 240.0);
            let mut element: Element<'_, Message> = container(panel.noise_controls(true))
                .padding(12)
                .width(Length::Fill)
                .into();
            let mut tree = Tree::new(element.as_widget());
            let node = element.as_widget_mut().layout(
                &mut tree,
                &renderer,
                &layout::Limits::new(Size::ZERO, size),
            );
            assert!(node.size().width <= size.width && node.size().height <= size.height);
            let viewport = Rectangle::with_size(size);
            element.as_widget_mut().update(
                &mut tree,
                &Event::Window(iced::window::Event::RedrawRequested(
                    std::time::Instant::now(),
                )),
                Layout::new(&node),
                mouse::Cursor::Unavailable,
                &renderer,
                &mut clipboard::Null,
                &mut Shell::new(&mut Vec::new()),
                &viewport,
            );
            let theme = appearance::theme(Default::default());
            element.as_widget().draw(
                &tree,
                &mut renderer,
                &theme,
                &renderer::Style {
                    text_color: appearance::TEXT,
                },
                Layout::new(&node),
                mouse::Cursor::Unavailable,
                &viewport,
            );
            let iced::Renderer::Secondary(renderer) = &mut renderer else {
                unreachable!()
            };
            let pixels = renderer.screenshot(Size::new(480, 240), 1.0, theme.palette().background);
            assert_eq!(pixels.len(), 480 * 240 * 4);
            assert!(
                pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|pixel| pixel != &pixels[..4])
            );
            // Same raw RGBA export as the existing message-menu fixture. A
            // caller may encode PNG without adding an image codec to the UI.
            let path = directory.join(format!("noise-controls-{locale}-{name}-480x240.rgba"));
            std::fs::write(&path, pixels)?;
            println!("{}", path.display());
        }
    }
    Ok(())
}
