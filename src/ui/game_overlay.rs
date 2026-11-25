use crate::localization::tr;
use crate::networking::room::Member;
use crate::ui::{controls, theme};
use eframe::egui;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Preferences {
    pub(crate) enabled: bool,
    pub(crate) position: Option<[f32; 2]>,
    pub(crate) font_size: f32,
    pub(crate) opacity_percent: u8,
    pub(crate) visible_members: u8,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            enabled: false,
            position: None,
            font_size: 14.0,
            opacity_percent: 85,
            visible_members: 8,
        }
    }
}

impl Preferences {
    pub(crate) fn normalized(&self) -> Self {
        Self {
            enabled: self.enabled,
            position: self.position.filter(|position| {
                position
                    .iter()
                    .all(|coordinate| coordinate.is_finite() && coordinate.abs() < 1_000_000.0)
            }),
            font_size: if self.font_size.is_finite() {
                self.font_size.clamp(10.0, 24.0)
            } else {
                14.0
            },
            opacity_percent: self.opacity_percent.clamp(30, 100),
            visible_members: self.visible_members.clamp(1, 20),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Participant {
    pub(crate) identity: String,
    pub(crate) name: String,
    pub(crate) speaking: bool,
    pub(crate) muted: bool,
    pub(crate) deafened: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub(crate) room: String,
    pub(crate) participants: Vec<Participant>,
    pub(crate) muted: bool,
    pub(crate) deafened: bool,
}

pub(crate) fn participants(members: &[Member]) -> Vec<Participant> {
    let mut participants: Vec<_> = members
        .iter()
        .filter(|member| member.presence.voice)
        .map(|member| Participant {
            identity: member.address.id.to_string(),
            name: member.name.clone(),
            speaking: member.presence.shows_speaking(),
            muted: member.presence.muted,
            deafened: member.presence.deafened,
        })
        .collect();
    participants.sort_by_cached_key(|participant| {
        (
            !participant.speaking,
            participant.name.to_lowercase(),
            participant.identity.clone(),
        )
    });
    participants
}

pub(crate) fn draw(
    interface: &mut egui::Ui,
    snapshot: &Snapshot,
    preferences: &Preferences,
    mut draw_avatar: impl FnMut(&mut egui::Ui, &Participant),
) -> egui::Rect {
    egui::Frame::new()
        .fill(egui::Color32::from_black_alpha(
            (u16::from(preferences.opacity_percent) * 255 / 100) as u8,
        ))
        .corner_radius(10)
        .inner_margin(12)
        .show(interface, |interface| {
            interface.set_width(interface.available_width());
            interface.take_available_height();
            let header = interface.add_sized(
                [interface.available_width(), preferences.font_size + 8.0],
                egui::Label::new(
                    egui::RichText::new(&snapshot.room)
                        .strong()
                        .size(preferences.font_size)
                        .color(theme::text_color()),
                )
                .truncate(),
            );
            interface.label(
                egui::RichText::new(tr!(
                    microphone_sound,
                    if snapshot.muted {
                        tr!(off_2)
                    } else {
                        tr!(on_2)
                    },
                    if snapshot.deafened {
                        tr!(off_2)
                    } else {
                        tr!(on_2)
                    }
                ))
                .size((preferences.font_size - 2.0).max(10.0))
                .color(theme::muted_text_color()),
            );
            interface.separator();
            for participant in snapshot
                .participants
                .iter()
                .take(usize::from(preferences.visible_members))
            {
                interface.push_id(&participant.identity, |interface| {
                    interface.horizontal(|interface| {
                        draw_avatar(interface, participant);
                        let suffix = if participant.deafened {
                            tr!(sound_off)
                        } else if participant.muted {
                            tr!(microphone_muted_2)
                        } else {
                            ""
                        };
                        interface.add(
                            egui::Label::new(
                                egui::RichText::new(format!("{}{suffix}", participant.name))
                                    .size(preferences.font_size)
                                    .color(if participant.speaking {
                                        theme::success_color()
                                    } else {
                                        theme::text_color()
                                    }),
                            )
                            .truncate(),
                        );
                    })
                });
            }
            let hidden = snapshot
                .participants
                .len()
                .saturating_sub(usize::from(preferences.visible_members));
            if hidden > 0 {
                interface.small(
                    egui::RichText::new(tr!(more_participants, hidden = hidden))
                        .color(theme::muted_text_color()),
                );
            }
            if snapshot.participants.is_empty() {
                interface.label(tr!(you_are_the_only_person_in_voice_chat));
            }
            header.rect
        })
        .inner
}

pub(crate) fn participant_row_height(font_size: f32) -> f32 {
    controls::avatar_extent(24.0).max(font_size * 1.5) + 6.0
}

pub(crate) fn window_height(preferences: &Preferences, participants: usize) -> f32 {
    let visible = usize::from(preferences.visible_members).min(participants);
    // Reserve the two heading lines at the chosen font size as well as the rows.
    let heading = 105.0 + (preferences.font_size - 14.0).max(0.0) * 3.0;
    heading
        + visible as f32 * participant_row_height(preferences.font_size)
        + if participants > visible { 22.0 } else { 0.0 }
}

pub(crate) fn limit_rows(preferences: &mut Preferences, participants: usize, height: f32) {
    while preferences.visible_members > 0 && window_height(preferences, participants) > height {
        preferences.visible_members -= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::{EndpointAddr, SecretKey};

    #[test]
    fn all_rows_fit_the_overlay_height_with_eight_and_twenty_speakers() {
        for count in [8, 20] {
            for font_size in [14.0, 24.0] {
                let context = egui::Context::default();
                theme::apply_theme(&context);
                let preferences = Preferences {
                    visible_members: count,
                    font_size,
                    ..Default::default()
                };
                let members = (1..=count)
                    .map(|index| member(index, &format!("Участник {index}"), true, true, false))
                    .collect::<Vec<_>>();
                let snapshot = Snapshot {
                    room: "Комната".into(),
                    participants: participants(&members),
                    muted: false,
                    deafened: false,
                };
                let height = window_height(&preferences, snapshot.participants.len());
                let mut used = egui::Rect::NOTHING;
                let mut output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(284.0, height),
                        )),
                        ..Default::default()
                    },
                    |interface| {
                        draw(
                            interface,
                            &snapshot,
                            &preferences,
                            |interface, participant| {
                                controls::avatar(
                                    interface,
                                    &participant.name,
                                    &participant.identity,
                                    24.0,
                                    participant.speaking,
                                );
                            },
                        );
                        used = interface.min_rect();
                    },
                );
                output.textures_delta.clear();
                assert!(
                    used.bottom() <= height,
                    "{count} speakers exceed overlay: {used:?}, height={height}"
                );
                let backdrop = egui::Color32::from_black_alpha(
                    (u16::from(preferences.opacity_percent) * 255 / 100) as u8,
                );
                assert!(
                    output.shapes.iter().any(|shape| {
                        matches!(&shape.shape, egui::Shape::Rect(rect)
                            if rect.fill == backdrop
                                && rect.rect.min.distance(egui::Pos2::ZERO) < 0.1
                                && rect.rect.max.distance(egui::pos2(284.0, height)) < 0.1)
                    }),
                    "Overlay background must cover the full width and height of the window"
                );
            }
        }
    }

    #[test]
    fn short_monitor_keeps_speakers_and_counts_the_rows_that_do_not_fit() {
        let mut preferences = Preferences {
            visible_members: 20,
            font_size: 24.0,
            ..Default::default()
        };
        limit_rows(&mut preferences, 20, 680.0);
        assert!(preferences.visible_members > 0 && preferences.visible_members < 20);
        let height = window_height(&preferences, 20);
        assert!(height <= 680.0);
        preferences.visible_members += 1;
        assert!(window_height(&preferences, 20) > 680.0);
    }

    #[test]
    fn defaults_do_not_enable_overlay_and_preferences_round_trip_without_moving_negative_monitors()
    {
        let legacy: Preferences = serde_json::from_str("{}").unwrap();
        assert_eq!(legacy, Preferences::default());
        assert!(!legacy.enabled);
        let preferences = Preferences {
            enabled: true,
            position: Some([-1800.0, 50.0]),
            font_size: 18.0,
            ..Default::default()
        };
        let saved: Preferences =
            serde_json::from_slice(&serde_json::to_vec(&preferences).unwrap()).unwrap();
        assert_eq!(saved.normalized(), preferences);
    }

    #[test]
    fn invalid_geometry_and_extreme_sizes_are_normalized_without_enabling_the_feature() {
        let preferences = Preferences {
            position: Some([f32::INFINITY, 30.0]),
            font_size: f32::NAN,
            opacity_percent: 0,
            visible_members: 255,
            ..Default::default()
        }
        .normalized();
        assert!(!preferences.enabled);
        assert!(preferences.position.is_none());
        assert_eq!(preferences.font_size, 14.0);
        assert_eq!(preferences.opacity_percent, 30);
        assert_eq!(preferences.visible_members, 20);
    }

    fn member(byte: u8, name: &str, voice: bool, speaking: bool, muted: bool) -> Member {
        Member {
            structured_calls: true,
            name: name.into(),
            address: EndpointAddr::new(SecretKey::from_bytes(&[byte; 32]).public()),
            contact: None,
            presence: crate::networking::room::Presence {
                voice,
                speaking,
                muted,
                ..Default::default()
            },
        }
    }

    #[test]
    fn only_voice_members_are_listed_and_live_speakers_precede_muted_members_without_a_room_limit()
    {
        let mut members = vec![
            member(1, "А", true, false, false),
            member(2, "Я", true, true, false),
            member(3, "Текст", false, true, false),
            member(4, "Микрофон", true, true, true),
        ];
        members.extend((5..=55).map(|byte| member(byte, "Друг", true, false, false)));
        let list = participants(&members);
        assert_eq!(list.len(), members.len() - 1);
        assert_eq!(list[0].name, "Я");
        assert!(list[0].speaking);
        assert!(
            !list
                .iter()
                .find(|participant| participant.name == "Микрофон")
                .unwrap()
                .speaking
        );
        let mut reversed = members.clone();
        reversed.reverse();
        assert_eq!(list, participants(&reversed));
    }
}
