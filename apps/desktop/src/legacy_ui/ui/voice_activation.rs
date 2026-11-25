use crate::localization::tr;
use crate::media::voice_activation::VoiceActivation;
use eframe::egui;
pub fn controls(
    interface: &mut egui::Ui,
    preferences: &mut VoiceActivation,
    push_to_talk: bool,
) -> bool {
    let previous = *preferences;
    interface.add_enabled_ui(!push_to_talk, |interface| {
        interface.checkbox(&mut preferences.enabled, tr!(voice_level_activation));
        interface.add_enabled_ui(preferences.enabled, |interface| {
            interface.add(
                egui::Slider::new(&mut preferences.threshold_decibels, -60..=-10)
                    .text(tr!(threshold_dbfs))
                    .suffix(tr!(db)),
            );
            interface.add(
                egui::Slider::new(&mut preferences.release_milliseconds, 0..=1000)
                    .text(tr!(hold_time_ms)),
            );
        });
    });
    interface.small(if push_to_talk {
        tr!(holding_the_push_to_talk_key_bypasses_the_threshold)
    } else {
        tr!(lower_the_threshold_for_quiet_speech_or_raise_it)
    });
    preferences.normalize();
    previous != *preferences
}
