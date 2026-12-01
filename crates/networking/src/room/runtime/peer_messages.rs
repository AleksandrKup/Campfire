use super::super::{Event, Member, protocol::RoomMessage};
use super::ConnectedPeers;
use crate::{call_states::CallOutcome, chat::MAX_CHAT_MESSAGE_BYTES};
use campfire_infrastructure::profile_avatar::ProfileAvatar;
use tokio::sync::mpsc;

pub(super) async fn receive(
    id: String,
    message: RoomMessage,
    own: &Member,
    peers: &mut ConnectedPeers,
    own_avatar: Option<&ProfileAvatar>,
    events: &mpsc::Sender<Event>,
) {
    match message {
        RoomMessage::ChangeMessage(change) => {
            if peers.contains_key(&id) && change.validate().is_ok() {
                let _ = events
                    .send(Event::MessageChanged { author: id, change })
                    .await;
            }
        }
        RoomMessage::Reaction(change) => {
            if peers.contains_key(&id)
                && change.is_valid(crate::chat::reactions::valid_reaction_author)
            {
                let _ = events.send(Event::Reaction { actor: id, change }).await;
            }
        }
        RoomMessage::Text(mut message) => {
            if let Some((member, _, _)) = peers.get(&id)
                && message.text.len() <= MAX_CHAT_MESSAGE_BYTES
                && message.id.len() <= 64
                && message.validate_revision().is_ok()
                && message.valid_files()
            {
                if message
                    .media
                    .as_ref()
                    .is_some_and(|media| !media.has_valid_metadata())
                {
                    message.media = None;
                }
                message.reply_to = message
                    .reply_to
                    .filter(|reference| !reference.points_to(&id, &message.id));
                message.author = id;
                message.name = member.name.clone();
                let _ = events.send(Event::Message(message)).await;
            }
        }
        RoomMessage::RequestAvatar(digest) => {
            if let Some((_, _, sender)) = peers.get(&id)
                && let Some(avatar) = own_avatar.filter(|avatar| avatar.digest() == digest)
            {
                let _ = sender.try_send(RoomMessage::Avatar(avatar.clone()));
            }
        }
        RoomMessage::Avatar(avatar) => {
            if peers.get(&id).is_some_and(|(member, _, _)| {
                member.presence.avatar_digest == Some(avatar.digest())
            }) {
                let _ = events.send(Event::Avatar { peer: id, avatar }).await;
            }
        }
        RoomMessage::Contact(address) => {
            if let Some((member, _, _)) = peers.get_mut(&id) {
                member.contact = Some(address);
            }
            let mut members = vec![own.clone()];
            members.extend(peers.values().map(|(member, _, _)| member.clone()));
            let _ = events.send(Event::Members(members)).await;
        }
        RoomMessage::FriendRequest(mut profile) => {
            if let Some((member, _, _)) = peers.get(&id)
                && profile.token.len() == 43
                && member
                    .contact
                    .as_ref()
                    .is_some_and(|address| address.id == profile.address.id)
            {
                profile.name = member.name.clone();
                profile.room_peer = id.clone();
                let _ = events
                    .send(Event::FriendRequest { peer: id, profile })
                    .await;
            }
        }
        RoomMessage::FriendAccepted {
            request_token,
            mut profile,
        } => {
            if let Some((member, _, _)) = peers.get(&id)
                && profile.token.len() == 43
                && request_token.len() == 43
                && member
                    .contact
                    .as_ref()
                    .is_some_and(|address| address.id == profile.address.id)
            {
                profile.name = member.name.clone();
                profile.room_peer = id.clone();
                let _ = events
                    .send(Event::FriendAccepted {
                        peer: id,
                        request_token,
                        profile,
                    })
                    .await;
            }
        }
        RoomMessage::Ring => {
            if let Some((member, _, _)) = peers.get(&id) {
                let _ = events
                    .send(Event::Ring {
                        peer: id,
                        name: member.name.clone(),
                        call_id: None,
                        channel: crate::voice_channels::VoiceChannel::General,
                    })
                    .await;
            }
        }
        RoomMessage::CallInChannel { signal, channel } => {
            if signal.is_valid()
                && signal.outcome == CallOutcome::Ringing
                && let Some((member, _, _)) = peers.get(&id)
            {
                let _ = events
                    .send(Event::Ring {
                        peer: id,
                        name: member.name.clone(),
                        call_id: Some(signal.call_id),
                        channel,
                    })
                    .await;
            }
        }
        RoomMessage::CallSignal(signal) => {
            if signal.is_valid()
                && let Some((member, _, _)) = peers.get(&id)
            {
                let event = if signal.outcome == CallOutcome::Ringing {
                    Event::Ring {
                        peer: id,
                        name: member.name.clone(),
                        call_id: Some(signal.call_id),
                        channel: crate::voice_channels::VoiceChannel::General,
                    }
                } else {
                    Event::CallAnswered { peer: id, signal }
                };
                let _ = events.send(event).await;
            }
        }
        RoomMessage::FriendDeclined(request_token) if request_token.len() == 43 => {
            let _ = events
                .send(Event::FriendDeclined {
                    peer: id,
                    request_token,
                })
                .await;
        }
        RoomMessage::FriendCancelled(request_token) if request_token.len() == 43 => {
            let _ = events
                .send(Event::FriendCancelled {
                    peer: id,
                    request_token,
                })
                .await;
        }
        RoomMessage::FriendDecisionAck(request_token) if request_token.len() == 43 => {
            let _ = events
                .send(Event::FriendDecisionAck {
                    peer: id,
                    request_token,
                })
                .await;
        }
        _ => {}
    }
}
