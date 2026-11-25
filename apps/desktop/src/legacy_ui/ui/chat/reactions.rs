use crate::chat::ChatMessage;
use crate::chat::{
    MessageKey,
    reactions::{ReactionBook, ReactionChange, ReactionEmoji},
};
use eframe::egui;
use std::collections::HashMap;

pub(crate) fn label(emoji: ReactionEmoji) -> &'static str {
    match emoji {
        ReactionEmoji::ThumbsUp => "👍 Нравится",
        ReactionEmoji::Heart => "❤ Сердце",
        ReactionEmoji::Laugh => "😄 Смех",
        ReactionEmoji::Surprise => "😮 Удивление",
        ReactionEmoji::Sad => "😢 Грусть",
        ReactionEmoji::Fire => "🔥 Огонь",
    }
}

pub(crate) fn show(
    interface: &mut egui::Ui,
    book: &ReactionBook,
    message: &ChatMessage,
    own_id: &str,
    names: &HashMap<String, String>,
    enabled: bool,
) -> Option<ReactionChange> {
    if message.is_deleted() {
        return None;
    }
    let target = MessageKey::from(message);
    if !ReactionEmoji::ALL
        .iter()
        .any(|emoji| book.actors(&target, *emoji).is_some())
    {
        return None;
    }
    let mut selected = None;
    interface.horizontal_wrapped(|interface| {
        for emoji in ReactionEmoji::ALL {
            let Some(actors) = book.actors(&target, emoji) else {
                continue;
            };
            let mine = actors.contains(own_id);
            interface.push_id(emoji, |interface| {
                if interface
                    .add_enabled(
                        enabled,
                        egui::Button::new(format!("{} {}", emoji.symbol(), actors.len()))
                            .selected(mine),
                    )
                    .on_hover_ui(|interface| {
                        let mut actor_names: Vec<_> = actors
                            .iter()
                            .map(|actor| {
                                let fingerprint = format!("{}…", &actor[..8]);
                                names.get(actor).map_or_else(
                                    || fingerprint.clone(),
                                    |name| format!("{name} · {fingerprint}"),
                                )
                            })
                            .collect();
                        actor_names.sort();
                        for name in actor_names.iter().take(20) {
                            interface.label(name);
                        }
                        if actors.len() > 20 {
                            interface.label(format!("И ещё {}", actors.len() - 20));
                        }
                    })
                    .clicked()
                {
                    selected = Some(ReactionChange {
                        target: target.clone(),
                        emoji,
                        enabled: !mine,
                    });
                }
            });
        }
    });
    selected
}
