use eframe::egui;
pub use crate::media::voice_activation::VoiceActivation;
pub fn controls(
    interface: &mut egui::Ui,
    preferences: &mut VoiceActivation,
    push_to_talk: bool,
) -> bool {
    let previous = *preferences;
    interface.add_enabled_ui(!push_to_talk, |interface| {
        interface.checkbox(&mut preferences.enabled, "Активация по уровню голоса");
        interface.add_enabled_ui(preferences.enabled, |interface| {
            interface.add(
                egui::Slider::new(&mut preferences.threshold_decibels, -60..=-10)
                    .text("Порог, дБFS")
                    .suffix(" дБ"),
            );
            interface.add(
                egui::Slider::new(&mut preferences.release_milliseconds, 0..=1000)
                    .text("Задержка закрытия, мс"),
            );
        });
    });
    interface.small(if push_to_talk {
        "При удержании клавиши порог не применяется."
    } else {
        "Уменьшите порог для тихого голоса; увеличьте, чтобы отсечь фон."
    });
    preferences.normalize();
    previous != *preferences
}

