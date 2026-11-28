use super::MAX_CONTROL_PACKET_BYTES;
use crate::call_states::CallSignal;
use crate::profile_avatar::{AvatarDigest, ProfileAvatar};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use iroh::{
    EndpointAddr,
    endpoint::{RecvStream, SendStream},
};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
const INVITATION_PREFIX: &str = "campfire:";

#[derive(Clone, Serialize, Deserialize)]
pub struct Invite {
    pub validity: super::invitations::InvitationValidity,
    pub version: u8,
    pub host: EndpointAddr,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) admission_seed: Option<EndpointAddr>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) participant_routes: Vec<EndpointAddr>,
    pub secret: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) private_call_members: Option<std::collections::BTreeSet<iroh::PublicKey>>,
    #[serde(default = "default_room_name")]
    pub name: String,
}
pub fn default_room_name() -> String {
    "Своя компания".into()
}
impl Invite {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 2 && self.secret.len() == 43,
            "Приглашение устарело или повреждено. Создайте новую комнату"
        );
        ensure!(
            self.admission_seed
                .as_ref()
                .is_none_or(|seed| self.private_call_members.is_none() && seed.addrs.len() <= 16),
            "Некорректный маршрут через организатора"
        );
        self.validate_private_call_members()?;
        ensure!(
            self.participant_routes.len() <= 8
                && self
                    .participant_routes
                    .iter()
                    .all(|route| route.addrs.len() <= 4)
                && (self.participant_routes.is_empty()
                    || (self.validity.automatic_admission && self.private_call_members.is_none())),
            "Некорректные маршруты участников"
        );
        ensure!(
            std::iter::once(&self.host)
                .chain(self.admission_seed.iter())
                .chain(self.participant_routes.iter())
                .flat_map(|address| &address.addrs)
                .all(|route| matches!(route, iroh::TransportAddr::Ip(_))),
            "Приглашение содержит непрямой маршрут. Попросите новое приглашение"
        );
        self.validate_signature()
    }
    pub fn encode(&self) -> Result<String> {
        self.validate()?;
        Ok(format!(
            "{INVITATION_PREFIX}{}",
            URL_SAFE_NO_PAD.encode(serde_json::to_vec(self)?)
        ))
    }
    pub fn parse(text: &str) -> Result<Self> {
        ensure!(text.len() < 32_768, "Слишком длинное приглашение");
        let trimmed = text.trim();
        let raw = trimmed
            .strip_prefix(INVITATION_PREFIX)
            .context("Нужно приглашение campfire:…")?;
        let bytes = URL_SAFE_NO_PAD
            .decode(raw)
            .map_err(|_| anyhow::anyhow!("Приглашение повреждено. Скопируйте его целиком"))?;
        let invite: Self = serde_json::from_slice(&bytes).map_err(|_| {
            anyhow::anyhow!("Приглашение устарело или повреждено. Попросите новое приглашение")
        })?;
        invite.validate()?;
        Ok(invite)
    }
    pub fn room_id(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut digest = Sha256::new();
        digest.update(b"campfire/room-id/2\0");
        digest.update([self.version]);
        digest.update(self.host.id.as_bytes());
        digest.update(self.secret.as_bytes());
        if let Some(members) = &self.private_call_members {
            digest.update(b"campfire/private-call-members/1\0");
            for member in members {
                digest.update(member.as_bytes());
            }
        }
        format!("{:x}", digest.finalize())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Member {
    #[serde(default)]
    pub structured_calls: bool,
    pub name: String,
    #[serde(rename = "addr")]
    pub address: EndpointAddr,
    #[serde(default)]
    pub presence: Presence,
    #[serde(default)]
    pub contact: Option<EndpointAddr>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct StreamPressure {
    pub(crate) blocked_writes: u64,
    pub(crate) delay_samples: u64,
    pub(crate) loss_samples: u64,
}

impl StreamPressure {
    pub(crate) fn label(&self) -> String {
        format!(
            "Счётчики у источника · Блокировки отправки {} · Рост задержки {} · Окна с потерями {}",
            self.blocked_writes, self.delay_samples, self.loss_samples,
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct ViewerStreamSample {
    pub publisher: iroh::EndpointId,
    pub received_fps: u16,
    pub decoded_fps: u16,
    pub presented_fps: u16,
    pub received_kbps: u32,
    pub rtt_ms: Option<u32>,
    pub outbound_loss_basis_points: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<crate::networking::connection_status::Route>,
    #[serde(default)]
    pub dropped: ViewerStreamDrops,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recent_presentation: Option<crate::media::stream_statistics::RecentPresentation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen_audio_playout: Option<crate::media::audio::ScreenAudioStatistics>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct VoiceLinkSample {
    pub speaker: iroh::EndpointId,
    pub playout: crate::media::voice_buffer::VoicePlayoutStatistics,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rtt_ms: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct ViewerStreamDrops {
    pub queue_full: u64,
    pub late: u64,
    pub waiting_keyframe: u64,
    pub decode_errors: u64,
    pub before_present: u64,
}

impl ViewerStreamDrops {
    pub(crate) fn since(self, previous: Self) -> Self {
        Self {
            queue_full: self.queue_full.saturating_sub(previous.queue_full),
            late: self.late.saturating_sub(previous.late),
            waiting_keyframe: self
                .waiting_keyframe
                .saturating_sub(previous.waiting_keyframe),
            decode_errors: self.decode_errors.saturating_sub(previous.decode_errors),
            before_present: self.before_present.saturating_sub(previous.before_present),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Presence {
    pub profile: crate::profile_presence::ProfilePresence,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) avatar_digest: Option<AvatarDigest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    pub voice: bool,
    pub(crate) voice_channel: Option<crate::voice_channels::VoiceChannel>,
    pub(crate) voice_epoch: u64,
    pub muted: bool,
    pub deafened: bool,
    pub sharing: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) stream_target_bps: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) stream_encoded_bps: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) stream_encoded_fps: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) stream_captured_fps: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) stream_source_stages: Option<crate::media::stream_statistics::SourceStages>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) stream_pressure: Option<StreamPressure>,
    pub speaking: bool,
    pub system_audio: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) stream_viewers: Vec<iroh::EndpointId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) stream_capture_target_fps: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) viewer_stream_samples: Vec<ViewerStreamSample>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) media_sample_id: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) voice_link_samples: Vec<VoiceLinkSample>,
}

impl Presence {
    pub(crate) fn shows_speaking(&self) -> bool {
        self.speaking && !self.muted && !self.deafened
    }

    pub(crate) fn is_in_voice_channel(&self, channel: crate::voice_channels::VoiceChannel) -> bool {
        self.voice && self.voice_channel == Some(channel)
    }
    pub(super) fn voice_route(&self) -> super::voice::VoiceRoute {
        if self.voice && self.voice_channel.is_some() && self.voice_epoch != 0 {
            super::voice::VoiceRoute {
                channel: self.voice_channel,
                epoch: self.voice_epoch,
            }
        } else {
            Default::default()
        }
    }

    pub(super) fn set_voice_route(&mut self, route: super::voice::VoiceRoute) {
        self.voice = route.channel.is_some();
        self.voice_channel = route.channel;
        self.voice_epoch = route.epoch;
        if !self.voice {
            self.speaking = false;
        }
    }
}

pub(crate) fn normalized_display_name(value: &str) -> Option<String> {
    let visible: String = value
        .chars()
        .filter(|character| !character.is_control())
        .take(40)
        .collect();
    let trimmed = visible.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatMessage {
    #[serde(
        default,
        skip_serializing_if = "crate::chat::channels::TextChannel::is_general"
    )]
    pub channel: crate::chat::channels::TextChannel,
    pub id: String,
    pub author: String,
    pub name: String,
    pub text: String,
    pub timestamp: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::chat::revisions::read_revision"
    )]
    pub(crate) revision: Option<crate::chat::revisions::MessageRevision>,
    #[serde(default)]
    pub attachment: Option<crate::networking::files::Attachment>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "crate::chat::attachments::read_attachments"
    )]
    pub attachments: Vec<crate::networking::files::Attachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<crate::chat::media::ChatMedia>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::chat::replies::read_reference"
    )]
    pub reply_to: Option<crate::chat::replies::ReplyReference>,
}
#[derive(Clone, Serialize, Deserialize)]
pub(super) enum RoomMessage {
    AdmissionDelegations(Vec<super::AdmissionDelegation>),
    AdmissionAuthorityRejected(super::AdmissionDelegation),
    SharedPins(Vec<super::SharedPin>),
    AccessDecision(super::AccessDecision),
    AccessRevoked(super::AccessDecision),
    AdmissionRejected {
        expired_invitation: bool,
        #[serde(default)]
        retryable: bool,
    },
    InvitationUpdated(Invite),
    SecureHello {
        #[serde(default)]
        admission_delegations: Vec<super::AdmissionDelegation>,
        #[serde(default)]
        access_decisions: Vec<super::AccessDecision>,
        invitation: Box<Invite>,
        member: Box<Member>,
        permit: Option<super::admission::Permit>,
        grant: Option<Box<super::admission::Permit>>,
    },
    Roster(Vec<Member>),
    Text(ChatMessage),
    ChangeMessage(crate::chat::revisions::MessageChange),
    Reaction(crate::chat::reactions::ReactionChange),
    Watch(bool),
    Presence(Presence),
    RequestAvatar(AvatarDigest),
    Avatar(ProfileAvatar),
    Contact(EndpointAddr),
    FriendRequest(crate::networking::contacts::Friend),
    FriendAccepted {
        request_token: String,
        profile: crate::networking::contacts::Friend,
    },
    FriendDeclined(String),
    FriendCancelled(String),
    FriendDecisionAck(String),
    Ring,
    CallSignal(CallSignal),
    CallInChannel {
        signal: CallSignal,
        channel: crate::voice_channels::VoiceChannel,
    },
}
pub(super) async fn write_wire(send_stream: &mut SendStream, value: &RoomMessage) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    ensure!(
        bytes.len() <= MAX_CONTROL_PACKET_BYTES,
        "Слишком большой пакет"
    );
    send_stream.write_u32(bytes.len() as u32).await?;
    send_stream.write_all(&bytes).await?;
    Ok(())
}
pub(super) async fn read_wire(receive_stream: &mut RecvStream) -> Result<RoomMessage> {
    super::super::framing::read_json_packet(receive_stream, MAX_CONTROL_PACKET_BYTES).await
}

#[cfg(test)]
mod mutation_tests {
    use super::*;
    use iroh::SecretKey;

    fn invitation() -> Invite {
        // Public synthetic fixture identity, never a saved application profile.
        let identity = SecretKey::from_bytes(&[17; 32]);
        let mut invite =
            Invite::create(identity.public().into(), "s".repeat(43), &identity).unwrap();
        invite
            .renew_at(
                &identity,
                super::super::InvitationLifetime::OneDay,
                1_700_000_000,
            )
            .unwrap();
        invite
    }
    #[test]
    fn invitations_require_direct_routes_for_the_host_and_any_other_entry_point() -> Result<()> {
        let mut invite = invitation();
        invite.validity.automatic_admission = true;
        let identity = SecretKey::from_bytes(&[17; 32]);
        invite.renew_at(
            &identity,
            super::super::InvitationLifetime::OneDay,
            1_700_000_000,
        )?;
        let relay = iroh::TransportAddr::Relay("https://relay.example.org/".parse()?);
        let direct = iroh::TransportAddr::Ip("192.0.2.10:12345".parse()?);
        invite.host.addrs.insert(direct);
        let code = invite.encode()?;
        assert_eq!(Invite::parse(&code)?.encode()?, code);
        let other = SecretKey::from_bytes(&[18; 32]).public();
        let mut host_route = invite.clone();
        host_route.host.addrs.insert(relay.clone());
        let mut admission_route = invite.clone();
        admission_route.admission_seed = Some(EndpointAddr::from_parts(other, [relay.clone()]));
        invite
            .participant_routes
            .push(EndpointAddr::from_parts(other, [relay]));
        for invalid in [host_route, admission_route, invite] {
            assert!(invalid.encode().is_err());
            let old_code = format!(
                "{INVITATION_PREFIX}{}",
                URL_SAFE_NO_PAD.encode(serde_json::to_vec(&invalid)?)
            );
            assert!(Invite::parse(&old_code).is_err());
        }
        Ok(())
    }
    async fn exercise(cases: usize) {
        use crate::chat::revisions::{MessageChange, MessageOperation, MessageVersion};
        let mut edited: ChatMessage = serde_json::from_value(serde_json::json!({"id":"message", "author":"author", "name":"Тест", "text":"Original", "timestamp":1})).unwrap();
        let edit = MessageChange {
            message_id: edited.id.clone(),
            version: MessageVersion {
                counter: 1,
                nonce: "a".repeat(32),
            },
            changed_at: 2,
            operation: MessageOperation::Edit {
                text: "Updated".into(),
            },
        };
        edit.apply_to("author", &mut edited).unwrap();
        let mut deleted = edited.clone();
        let deletion = MessageChange {
            message_id: edited.id.clone(),
            version: MessageVersion {
                counter: 2,
                nonce: "b".repeat(32),
            },
            changed_at: 3,
            operation: MessageOperation::Delete,
        };
        deletion.apply_to("author", &mut deleted).unwrap();
        let payloads = [
            RoomMessage::Ring,
            RoomMessage::Watch(true),
            RoomMessage::Presence(Presence::default()),
            RoomMessage::InvitationUpdated(invitation()),
            RoomMessage::ChangeMessage(edit),
            RoomMessage::ChangeMessage(deletion),
            RoomMessage::Text(edited),
            RoomMessage::Text(deleted),
            RoomMessage::Reaction(crate::chat::reactions::ReactionChange {
                target: serde_json::from_value(serde_json::json!({"author":iroh::SecretKey::from_bytes(&[1; 32]).public().to_string(),"id":"reaction-target"})).unwrap(),
                emoji: crate::chat::reactions::ReactionEmoji::Fire,
                enabled: true,
            }),
        ]
        .iter()
        .map(|message| serde_json::to_vec(message).unwrap())
        .collect();
        super::super::super::framing::exercise_json_corpus::<RoomMessage>(
            payloads,
            MAX_CONTROL_PACKET_BYTES,
            cases,
            0xca6f_3001,
        )
        .await;
        let encoded = invitation().encode().unwrap();
        let raw = serde_json::to_vec(&invitation()).unwrap();
        let seeds = vec![
            vec![],
            encoded.as_bytes().to_vec(),
            raw,
            b"campfire1:bad".to_vec(),
            vec![b'x'; 32_767],
        ];
        let mut accepted = 0;
        for (index, bytes) in
            crate::parser_mutations::MutationCorpus::new(0xca6f_3002, seeds, cases).enumerate()
        {
            let mut texts = vec![String::from_utf8_lossy(&bytes).into_owned()];
            texts.push(format!(
                "{INVITATION_PREFIX}{}",
                URL_SAFE_NO_PAD.encode(&bytes)
            ));
            for text in texts {
                if let Ok(invite) = Invite::parse(&text) {
                    invite.validate().unwrap();
                    let restored = Invite::parse(&invite.encode().unwrap()).unwrap();
                    assert_eq!(
                        restored.room_id(),
                        invite.room_id(),
                        "Invitation mutation case={index}"
                    );
                    accepted += 1;
                }
            }
        }
        assert!(accepted > 0);
        assert!(Invite::parse(&"x".repeat(32_768)).is_err());
        println!(
            "Invitation mutation seed={}, cases={cases}, accepted={accepted}",
            0xca6f_3002u64
        );
    }
    #[tokio::test]
    async fn room_frame_and_signed_invitation_mutations_keep_parser_invariants() {
        exercise(5_000).await;
    }
    #[tokio::test]
    #[ignore = "Explicit 100000-case room/invitation campaign; no connections"]
    async fn extended_room_parser_mutation_campaign() {
        exercise(100_000).await;
    }
}

#[cfg(test)]
mod prefix_tests {
    use super::*;
    use iroh::SecretKey;

    #[test]
    fn the_stable_prefix_preserves_the_signed_room_and_rejects_numbered_prefixes() {
        let creator = SecretKey::generate();
        let invitation = Invite::create(creator.public().into(), "a".repeat(43), &creator).unwrap();
        let encoded = invitation.encode().unwrap();
        let payload = encoded
            .strip_prefix("campfire:")
            .expect("Invitations use the stable prefix");
        for input in [&encoded, &format!("  {encoded}\r\n")] {
            let restored = Invite::parse(input).unwrap();
            assert_eq!(restored.room_id(), invitation.room_id());
            assert_eq!(restored.validity, invitation.validity);
            assert_eq!(restored.version, 2);
            assert_eq!(restored.encode().unwrap(), encoded);
        }
        for prefix in ["campfire1:", "campfire2:", "campfire3:"] {
            assert!(Invite::parse(&format!("{prefix}{payload}")).is_err());
        }
    }

    #[test]
    fn the_stable_prefix_still_checks_the_internal_version_and_signature() {
        let creator = SecretKey::generate();
        let invitation = Invite::create(creator.public().into(), "b".repeat(43), &creator).unwrap();
        for version in [1, 3] {
            let mut changed = serde_json::to_value(&invitation).unwrap();
            changed["version"] = version.into();
            let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&changed).unwrap());
            assert!(Invite::parse(&format!("campfire:{payload}")).is_err());
        }
        let mut changed = serde_json::to_value(&invitation).unwrap();
        changed["validity"]["expires_at"] = (invitation.validity.expires_at + 1).into();
        let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&changed).unwrap());
        assert!(Invite::parse(&format!("campfire:{payload}")).is_err());
    }
}
