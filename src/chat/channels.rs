use crate::localization::tr;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextChannel {
    #[default]
    General,
    Games,
    Media,
}

impl TextChannel {
    pub const ALL: [Self; 3] = [Self::General, Self::Games, Self::Media];

    pub fn label(self) -> &'static str {
        match self {
            Self::General => tr!(general),
            Self::Games => tr!(games),
            Self::Media => tr!(media),
        }
    }

    pub fn is_general(&self) -> bool {
        *self == Self::General
    }

    /// Preserve old general-channel draft/read-marker keys without migration loss.
    pub fn scope(self, room_id: &str) -> String {
        match self {
            Self::General => room_id.to_owned(),
            Self::Games => format!("{room_id}/games"),
            Self::Media => format!("{room_id}/media"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message() -> crate::networking::room::ChatMessage {
        serde_json::from_value(serde_json::json!({"id":"1".repeat(32),"author":"ab".repeat(32),"name":"Synthetic","text":"Before","timestamp":1})).unwrap()
    }

    #[test]
    fn legacy_history_defaults_to_general_and_unknown_channels_are_rejected() {
        let mut message = message();
        assert_eq!(message.channel, TextChannel::General);
        let json = serde_json::to_value(&message).unwrap();
        assert!(json.get("channel").is_none());
        message.channel = TextChannel::Media;
        let mut json = serde_json::to_value(&message).unwrap();
        assert_eq!(json["channel"], "media");
        assert_eq!(
            serde_json::from_value::<crate::networking::room::ChatMessage>(json.clone())
                .unwrap()
                .channel,
            TextChannel::Media
        );
        json["channel"] = serde_json::json!("unsupported-channel");
        assert!(serde_json::from_value::<crate::networking::room::ChatMessage>(json).is_err());
    }

    #[test]
    fn reading_one_channel_does_not_clear_another_channels_unread_boundary() {
        let general = message();
        let mut games = message();
        games.channel = TextChannel::Games;
        games.id = "2".repeat(32);
        let mut markers = crate::read_markers::ReadMarkers::default();
        markers.read_all("room", None);
        markers.read_all(&TextChannel::Games.scope("room"), None);
        markers.receive("room", &general, "self");
        markers.receive(&TextChannel::Games.scope("room"), &games, "self");
        markers.read_all("room", Some(&general));
        let history = [general, games.clone()];
        markers.reconcile(
            &TextChannel::Games.scope("room"),
            history
                .iter()
                .filter(|message| message.channel == TextChannel::Games),
            "self",
        );
        assert_eq!(markers.count("room"), 0);
        assert_eq!(markers.count(&TextChannel::Games.scope("room")), 1);
        assert!(
            markers
                .first(&TextChannel::Games.scope("room"))
                .unwrap()
                .matches(&games)
        );
    }

    #[test]
    fn a_revision_cannot_move_an_existing_message_to_another_channel() {
        use crate::chat::revisions::{MessageChange, MessageOperation};
        let mut original = message();
        let mut incoming = original.clone();
        let change = MessageChange::new(
            &original,
            &original.author,
            MessageOperation::Edit {
                text: "After".into(),
            },
        )
        .unwrap();
        change.apply_to(&original.author, &mut incoming).unwrap();
        incoming.channel = TextChannel::Games;
        assert!(original.merge_revision(&incoming).is_err());
        assert_eq!(original.text, "Before");
    }
    #[test]
    fn channel_scopes_preserve_general_history_and_isolate_other_drafts() {
        let mut drafts = crate::chat_drafts::ChatDrafts::default();
        drafts.remember("room", "Legacy draft");
        drafts.remember(&TextChannel::Games.scope("room"), "Game draft");
        drafts.remember(&TextChannel::Media.scope("room"), "Media draft");
        assert_eq!(
            drafts.text(&TextChannel::General.scope("room")),
            "Legacy draft"
        );
        assert_eq!(drafts.text(&TextChannel::Games.scope("room")), "Game draft");
        assert_eq!(
            drafts.text(&TextChannel::Media.scope("room")),
            "Media draft"
        );
        assert_eq!(drafts.text(&TextChannel::Games.scope("other-room")), "");
    }
}
