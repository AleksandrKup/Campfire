use super::Campfire;
use crate::localization::tr;
use eframe::egui;
use std::collections::HashMap;

impl Campfire {
    pub(super) fn mention_names(&self) -> HashMap<String, String> {
        let mut names: HashMap<_, _> = self
            .room
            .members
            .iter()
            .map(|member| (member.address.id.to_string(), member.name.clone()))
            .collect();
        if !self.room.own_id.is_empty() {
            names.insert(
                self.room.own_id.clone(),
                self.settings.room_display_name(self.room.id.as_deref()),
            );
        }
        names
    }

    pub(super) fn draw_mention_picker(
        &mut self,
        interface: &mut egui::Ui,
        editor: &mut egui::text_edit::TextEditOutput,
    ) -> bool {
        let mut inserted = false;
        let mut selected = None;
        interface
            .menu_button("@", |interface| {
                interface.set_max_width(350.0);
                interface.label(tr!(mention_a_member));
                interface.add(
                    egui::TextEdit::singleline(&mut self.chat.mention_query)
                        .hint_text(tr!(name_or_public_key))
                        .char_limit(80)
                        .desired_width(300.0),
                );
                let query = self.chat.mention_query.trim().to_lowercase();
                let mut candidates: Vec<_> = self
                    .mention_names()
                    .into_iter()
                    .filter(|(identity, name)| {
                        crate::chat::mentions::valid_identity(identity)
                            && (name.to_lowercase().contains(&query) || identity.contains(&query))
                    })
                    .collect();
                candidates
                    .sort_by_cached_key(|(identity, name)| (name.to_lowercase(), identity.clone()));
                if candidates.is_empty() {
                    interface.label(tr!(no_matching_members));
                }
                egui::ScrollArea::vertical().max_height(240.0).show_rows(
                    interface,
                    24.0,
                    candidates.len(),
                    |interface, rows| {
                        for index in rows {
                            let (identity, name) = &candidates[index];
                            let label = format!("{name} · {}", &identity[..8]);
                            if interface.button(label).on_hover_text(identity).clicked() {
                                selected = Some(identity.clone());
                                interface.close();
                            }
                        }
                    },
                );
                interface.small(tr!(keys_distinguish_members_with_the_same_name_selecting_a));
            })
            .response
            .on_hover_text(tr!(mention_a_member));
        if let Some(identity) = selected {
            let end = self.chat.draft.chars().count();
            let selection = editor.state.cursor.char_range().map_or(end..end, |range| {
                let range = range.as_sorted_char_range();
                range.start.0..range.end.0
            });
            match crate::chat::mentions::insert(
                &mut self.chat.draft,
                selection,
                &identity,
                crate::networking::room::MAX_CHAT_MESSAGE_BYTES,
            ) {
                Ok(cursor) => {
                    inserted = true;
                    editor
                        .state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::one(
                            egui::text::CCursor::new(cursor),
                        )));
                    editor
                        .state
                        .clone()
                        .store(interface.ctx(), editor.response.id);
                    editor.response.request_focus();
                    self.chat.mention_query.clear();
                    self.remember_draft();
                }
                Err(error) => self.status = error.to_string(),
            }
        }
        inserted
    }
}
