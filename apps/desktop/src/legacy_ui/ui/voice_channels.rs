use super::{
    controls::{self, Icon},
    theme,
};
use crate::localization::tr;
use crate::{networking::room::Member, voice_channels::VoiceChannel};
use eframe::egui::{self, RichText};

pub(crate) fn channel_label(channel: VoiceChannel) -> &'static str {
    match channel {
        VoiceChannel::General => tr!(general),
        VoiceChannel::Games => tr!(games),
        VoiceChannel::Chill => tr!(chill),
    }
}

pub(crate) fn show(
    interface: &mut egui::Ui,
    members: &[Member],
    selected: Option<VoiceChannel>,
    in_voice: bool,
    mut draw_avatar: impl FnMut(&mut egui::Ui, &Member),
) -> Option<VoiceChannel> {
    let mut chosen = None;
    for channel in VoiceChannel::ALL {
        let count = members
            .iter()
            .filter(|member| member.presence.is_in_voice_channel(channel))
            .count();
        let label = if count == 0 {
            channel_label(channel).into()
        } else {
            format!("{} ({count})", channel_label(channel))
        };
        interface.push_id(("voice_channel", channel), |interface| {
            if controls::navigation_row(
                interface,
                &label,
                Some(Icon::Sound),
                selected == Some(channel),
            )
            .on_hover_text(if in_voice && selected == Some(channel) {
                tr!(you_are_in, channel_label(channel))
            } else {
                tr!(join_voice_channel, channel_label(channel))
            })
            .clicked()
            {
                chosen = Some(channel);
            }
            for member in members
                .iter()
                .filter(|member| member.presence.is_in_voice_channel(channel))
            {
                interface.horizontal(|interface| {
                    interface.add_space(31.0);
                    draw_avatar(interface, member);
                    let color = if member.presence.muted {
                        theme::muted_text_color()
                    } else {
                        theme::text_color()
                    };
                    interface
                        .add(egui::Label::new(RichText::new(&member.name).color(color)).truncate())
                        .on_hover_text(&member.name);
                });
            }
        });
    }
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_groups_members_by_channel_and_clicks_the_requested_destination() {
        let context = egui::Context::default();
        theme::apply_theme(&context);
        let members: Vec<_> = VoiceChannel::ALL
            .into_iter()
            .enumerate()
            .map(|(index, channel)| Member {
                structured_calls: true,
                name: format!("Friend {index}"),
                address: iroh::EndpointAddr::new(
                    iroh::SecretKey::from_bytes(&[index as u8 + 1; 32]).public(),
                ),
                presence: crate::networking::room::Presence {
                    voice: true,
                    voice_channel: Some(channel),
                    ..Default::default()
                },
                contact: None,
            })
            .collect();
        let mut selected = None;
        let mut draw = |events| {
            let mut output = context.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |interface| {
                    if let Some(channel) = show(
                        interface,
                        &members,
                        Some(VoiceChannel::General),
                        true,
                        |interface, member| {
                            controls::avatar(
                                interface,
                                &member.name,
                                &member.address.id.to_string(),
                                21.0,
                                member.presence.speaking,
                            );
                        },
                    ) {
                        selected = Some(channel);
                    }
                },
            );
            let mut labels = Vec::new();
            let mut games = None;
            for shape in &output.shapes {
                if let egui::Shape::Text(text) = &shape.shape {
                    labels.push(text.galley.job.text.clone());
                    if text.galley.job.text == "Игры (1)" {
                        games = Some(text.pos + text.galley.size() * 0.5);
                    }
                }
            }
            output.textures_delta.clear();
            (labels, games)
        };
        draw(Vec::new());
        let (labels, games) = draw(Vec::new());
        let position = games.expect("Games channel must be visible");
        assert_eq!(
            labels
                .iter()
                .filter(|text| text.starts_with("Friend "))
                .count(),
            3
        );
        for channel in VoiceChannel::ALL {
            assert!(labels.contains(&format!("{} (1)", channel_label(channel))));
        }
        for pressed in [true, false] {
            draw(vec![
                egui::Event::PointerMoved(position),
                egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        assert_eq!(selected, Some(VoiceChannel::Games));
    }
}
