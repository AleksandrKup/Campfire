use super::theme::{GREEN, MUTED, RED};
use crate::profile_presence::{PresenceMode, ProfilePresence};
use eframe::egui::{self, Color32, RichText};

pub(crate) fn color(mode: PresenceMode) -> Color32 {
    match mode {
        PresenceMode::Online => GREEN,
        PresenceMode::Away => Color32::from_rgb(240, 180, 65),
        PresenceMode::DoNotDisturb => RED,
        PresenceMode::Invisible => MUTED,
    }
}

pub(crate) fn show(interface: &mut egui::Ui, presence: &ProfilePresence, connected: bool) {
    let presence = presence.normalized();
    if !presence.visible_to_friends(connected) {
        interface.label(RichText::new("Не в сети").color(MUTED));
        return;
    }
    interface.label(RichText::new(presence.mode.label()).color(color(presence.mode)));
    if !presence.status.is_empty() {
        interface
            .add(
                egui::Label::new(RichText::new(&presence.status).size(12.0).color(MUTED))
                    .truncate(),
            )
            .on_hover_text(&presence.status);
    }
    if let Some(name) = &presence.activity {
        interface
            .add(
                egui::Label::new(
                    RichText::new(format!("Играет в {name}"))
                        .size(12.0)
                        .color(GREEN),
                )
                .truncate(),
            )
            .on_hover_text(format!("Играет в {name}"));
    }
}
