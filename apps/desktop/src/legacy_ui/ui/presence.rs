use super::theme::{danger_color, muted_text_color, success_color};
use crate::localization::tr;
use crate::profile_presence::{PresenceMode, ProfilePresence};
use eframe::egui::{self, Color32, RichText};

pub(crate) fn color(mode: PresenceMode) -> Color32 {
    match mode {
        PresenceMode::Online => success_color(),
        PresenceMode::Away => Color32::from_rgb(240, 180, 65),
        PresenceMode::DoNotDisturb => danger_color(),
        PresenceMode::Invisible => muted_text_color(),
    }
}

pub(crate) fn show(interface: &mut egui::Ui, presence: &ProfilePresence, connected: bool) {
    let presence = presence.normalized();
    if !presence.visible_to_friends(connected) {
        interface.label(RichText::new(tr!(offline)).color(muted_text_color()));
        return;
    }
    interface.label(RichText::new(presence.mode.label()).color(color(presence.mode)));
    if !presence.status.is_empty() {
        interface
            .add(
                egui::Label::new(
                    RichText::new(&presence.status)
                        .size(12.0)
                        .color(muted_text_color()),
                )
                .truncate(),
            )
            .on_hover_text(&presence.status);
    }
    if let Some(name) = &presence.activity {
        interface
            .add(
                egui::Label::new(
                    RichText::new(tr!(playing, name = name))
                        .size(12.0)
                        .color(success_color()),
                )
                .truncate(),
            )
            .on_hover_text(tr!(playing, name = name));
    }
}
