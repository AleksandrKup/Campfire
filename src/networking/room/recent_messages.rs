use super::{ChatMessage, RoomMessage};
use std::{
    collections::{HashSet, VecDeque},
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

const MAX_MESSAGES: usize = 64;
const MAX_BYTES: usize = 1024 * 1024;
const REPLAY_LIFETIME: Duration = Duration::from_secs(60);

struct RecentMessage {
    message: ChatMessage,
    recipients: HashSet<String>,
    sent_at: Instant,
    bytes: usize,
}

/// A short RAM-only replay buffer covers an interrupted link replacement.
/// Replays keep the original author/id and go only to original recipients;
/// the application already deduplicates these identifiers before persistence.
#[derive(Default)]
pub(super) struct RecentMessages {
    messages: VecDeque<RecentMessage>,
    bytes: usize,
}
impl RecentMessages {
    pub(super) fn remember<'a>(
        &mut self,
        message: &ChatMessage,
        recipients: impl Iterator<Item = &'a String>,
    ) {
        let recipients: HashSet<_> = recipients.cloned().collect();
        if recipients.is_empty() {
            return;
        }
        let Ok(bytes) = serde_json::to_vec(message).map(|bytes| bytes.len()) else {
            return;
        };
        if bytes > MAX_BYTES {
            return;
        }
        self.messages.push_back(RecentMessage {
            message: message.clone(),
            recipients,
            sent_at: Instant::now(),
            bytes,
        });
        self.bytes += bytes;
        self.trim(Instant::now());
    }
    pub(super) fn replay(&mut self, recipient: &str, sender: &mpsc::Sender<RoomMessage>) {
        self.trim(Instant::now());
        for entry in &self.messages {
            if entry.recipients.contains(recipient) {
                let _ = sender.try_send(RoomMessage::Text(entry.message.clone()));
            }
        }
    }
    fn trim(&mut self, now: Instant) {
        while self.messages.front().is_some_and(|message| {
            now.saturating_duration_since(message.sent_at) >= REPLAY_LIFETIME
        }) || self.messages.len() > MAX_MESSAGES
            || self.bytes > MAX_BYTES
        {
            if let Some(message) = self.messages.pop_front() {
                self.bytes -= message.bytes;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replay_is_bounded_keeps_ids_and_never_discloses_older_messages_to_a_new_recipient() {
        let mut recent = RecentMessages::default();
        let recipients = ["original-peer".to_owned()];
        for index in 0..100 {
            let message: ChatMessage = serde_json::from_value(serde_json::json!({"id":format!("message-{index}"),"author":"own-key","name":"Own","text":"x".repeat(20_000),"timestamp":0})).unwrap();
            recent.remember(&message, recipients.iter());
        }
        assert!(recent.messages.len() <= MAX_MESSAGES && recent.bytes <= MAX_BYTES);
        let (sender, mut receiver) = mpsc::channel(128);
        recent.replay("new-peer", &sender);
        assert!(receiver.try_recv().is_err());
        let last = recent.messages.back().unwrap().message.id.clone();
        recent.replay("original-peer", &sender);
        let mut replayed = Vec::new();
        while let Ok(RoomMessage::Text(message)) = receiver.try_recv() {
            assert_eq!(message.author, "own-key");
            replayed.push(message.id);
        }
        assert_eq!(replayed.last(), Some(&last));
        recent.trim(Instant::now() + REPLAY_LIFETIME);
        assert!(recent.messages.is_empty());
        assert_eq!(recent.bytes, 0);
    }
}
