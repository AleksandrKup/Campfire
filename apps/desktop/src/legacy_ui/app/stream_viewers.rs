use super::Campfire;
use crate::localization::tr;
use crate::networking::room::Member;
use eframe::egui;

impl Campfire {
    pub(super) fn stream_viewers_menu(&self, interface: &mut egui::Ui, publisher: &Member) {
        let viewer_ids = &publisher.presence.stream_viewers;
        interface.menu_button(tr!(viewers, viewer_ids.len()), |interface| {
            if viewer_ids.is_empty() {
                interface.label(tr!(no_viewers_yet));
                return;
            }
            let mut names = Vec::new();
            for member in &self.room.members {
                if viewer_ids.binary_search(&member.address.id).is_ok() {
                    let name = if member.address.id.to_string() == self.room.own_id {
                        tr!(you, member.name)
                    } else {
                        member.name.clone()
                    };
                    names.push(name);
                }
            }
            names.sort_by_cached_key(|name| name.to_lowercase());
            let unknown_count = viewer_ids.len().saturating_sub(names.len());
            egui::ScrollArea::vertical()
                .max_height(220.0)
                .show(interface, |interface| {
                    for name in names {
                        interface.label(name);
                    }
                    if unknown_count > 0 {
                        interface.weak(tr!(names_unavailable, unknown_count = unknown_count));
                    }
                });
        });
    }
}
