use super::MAX_CONTROL_PACKET_BYTES;
use crate::call_states::CallSignal;
use crate::chat::ChatMessage;
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use campfire_application::room::admission::AdmissionFailure;
use campfire_domain::voice_channels::VoiceRoute;
use campfire_infrastructure::profile_avatar::{AvatarDigest, ProfileAvatar};
use iroh::{
    EndpointAddr, Signature,
    endpoint::{RecvStream, SendStream},
};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
const INVITATION_PREFIX: &str = "campfire:";

pub(super) fn decode_signature(encoded: &str) -> Result<Signature> {
    let bytes = URL_SAFE_NO_PAD.decode(encoded)?;
    Ok(Signature::try_from(bytes.as_slice())?)
}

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
    pub fn validate(&self) -> Result<(), AdmissionFailure> {
        if self.version != 2 || self.secret.len() != 43 {
            return Err(AdmissionFailure::InvitationInvalid);
        }
        if self
            .admission_seed
            .as_ref()
            .is_some_and(|seed| self.private_call_members.is_some() || seed.addrs.len() > 16)
        {
            return Err(AdmissionFailure::InvitationInvalid);
        }
        self.validate_private_call_members()?;
        if self.participant_routes.len() > 8
            || self
                .participant_routes
                .iter()
                .any(|route| route.addrs.len() > 4)
            || (!self.participant_routes.is_empty()
                && (!self.validity.automatic_admission || self.private_call_members.is_some()))
        {
            return Err(AdmissionFailure::InvitationInvalid);
        }
        if std::iter::once(&self.host)
            .chain(self.admission_seed.iter())
            .chain(self.participant_routes.iter())
            .flat_map(|address| &address.addrs)
            .any(|route| !matches!(route, iroh::TransportAddr::Ip(_)))
        {
            return Err(AdmissionFailure::InvitationIndirectRoute);
        }
        self.validate_signature()
    }
    pub fn encode(&self) -> Result<String> {
        self.validate()?;
        Ok(format!(
            "{INVITATION_PREFIX}{}",
            URL_SAFE_NO_PAD.encode(serde_json::to_vec(self)?)
        ))
    }
    pub fn parse(text: &str) -> Result<Self, AdmissionFailure> {
        if text.len() >= 32_768 {
            return Err(AdmissionFailure::InvitationTooLong);
        }
        let trimmed = text.trim();
        let raw = trimmed
            .strip_prefix(INVITATION_PREFIX)
            .ok_or(AdmissionFailure::InvitationPrefix)?;
        let bytes = URL_SAFE_NO_PAD
            .decode(raw)
            .map_err(|_| AdmissionFailure::InvitationIncomplete)?;
        let invite: Self =
            serde_json::from_slice(&bytes).map_err(|_| AdmissionFailure::InvitationInvalid)?;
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

impl From<campfire_application::media_statistics::SendPressureSample> for StreamPressure {
    fn from(sample: campfire_application::media_statistics::SendPressureSample) -> Self {
        Self {
            blocked_writes: sample.blocked_writes,
            delay_samples: sample.delay_samples,
            loss_samples: sample.loss_samples,
        }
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
    pub route: Option<crate::connection_status::Route>,
    #[serde(default)]
    pub dropped: ViewerStreamDrops,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recent_presentation: Option<campfire_application::media_statistics::RecentPresentation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen_audio_playout: Option<campfire_application::media_statistics::ScreenAudioStatistics>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct VoiceLinkSample {
    pub speaker: iroh::EndpointId,
    pub playout: campfire_application::media_statistics::VoicePlayoutStatistics,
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

impl From<campfire_application::media_statistics::VideoDropCounts> for ViewerStreamDrops {
    fn from(dropped: campfire_application::media_statistics::VideoDropCounts) -> Self {
        Self {
            queue_full: dropped.queue_full,
            late: dropped.late,
            waiting_keyframe: dropped.waiting_keyframe,
            decode_errors: dropped.decode_errors,
            before_present: dropped.before_present,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Presence {
    /// Sent in SecureHello only. A later presence update cannot change it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) visit: Option<super::continuity::Visit>,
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
    /// Unchanged when replacing the source, fresh after an explicit stop.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub broadcast_id: Option<u64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hevc_decode: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) stream_target_bps: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) stream_encoded_bps: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) stream_encoded_fps: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) stream_captured_fps: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) stream_source_stages: Option<campfire_application::media_statistics::SourceStages>,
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
    pub(super) fn update_without_visit(&self) -> Self {
        Self {
            visit: None,
            ..self.clone()
        }
    }

    pub fn profile_update(
        profile: crate::profile_presence::ProfilePresence,
        display_name: Option<String>,
        muted: bool,
        deafened: bool,
        speaking: bool,
    ) -> Self {
        Self {
            profile,
            display_name,
            muted,
            deafened,
            speaking,
            ..Self::default()
        }
    }

    pub fn avatar_digest(&self) -> Option<AvatarDigest> {
        self.avatar_digest
    }

    pub fn voice_route(&self) -> VoiceRoute {
        VoiceRoute::from_presence(self.voice, self.voice_channel, self.voice_epoch)
    }

    pub(super) fn set_voice_route(&mut self, route: VoiceRoute) {
        self.voice_channel = route.channel();
        self.voice = self.voice_channel.is_some();
        self.voice_epoch = route.epoch().map_or(0, std::num::NonZeroU64::get);
        if !self.voice {
            self.speaking = false;
        }
    }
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
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        retryable: bool,
    },
    InvitationUpdated(Invite),
    SecureHello {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        chat_stream: bool,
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
    WatchBroadcast(u64),
    Presence(Presence),
    RequestAvatar(AvatarDigest),
    Avatar(ProfileAvatar),
    Contact(EndpointAddr),
    FriendRequest(crate::contact_model::Friend),
    FriendAccepted {
        request_token: String,
        profile: crate::contact_model::Friend,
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

#[cfg(feature = "test-support")]
pub(crate) mod mutation_tests {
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

    pub(crate) fn invitations_require_direct_routes_for_the_host_and_any_other_entry_point()
    -> Result<()> {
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
            assert_eq!(
                Invite::parse(&old_code).err(),
                Some(AdmissionFailure::InvitationIndirectRoute)
            );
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
            RoomMessage::WatchBroadcast(7),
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
        assert_eq!(
            Invite::parse(&"x".repeat(32_768)).err(),
            Some(AdmissionFailure::InvitationTooLong)
        );
        println!(
            "Invitation mutation seed={}, cases={cases}, accepted={accepted}",
            0xca6f_3002u64
        );
    }

    pub(crate) async fn room_frame_and_signed_invitation_mutations_keep_parser_invariants() {
        exercise(5_000).await;
    }

    pub(crate) async fn extended_room_parser_mutation_campaign() {
        exercise(100_000).await;
    }
}

#[cfg(feature = "test-support")]
pub(crate) mod prefix_tests {
    use super::*;
    use iroh::SecretKey;

    pub(crate) fn the_stable_prefix_preserves_the_signed_room_and_validates_the_envelope() {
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
        assert_eq!(
            Invite::parse("campfire:!").err(),
            Some(AdmissionFailure::InvitationIncomplete)
        );
        for prefix in ["campfire1:", "campfire2:", "campfire3:"] {
            assert_eq!(
                Invite::parse(&format!("{prefix}{payload}")).err(),
                Some(AdmissionFailure::InvitationPrefix)
            );
        }
        for version in [1, 3] {
            let mut changed = serde_json::to_value(&invitation).unwrap();
            changed["version"] = version.into();
            let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&changed).unwrap());
            assert_eq!(
                Invite::parse(&format!("campfire:{payload}")).err(),
                Some(AdmissionFailure::InvitationInvalid)
            );
        }
        let mut changed = serde_json::to_value(&invitation).unwrap();
        changed["validity"]["expires_at"] = (invitation.validity.expires_at - 1).into();
        let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&changed).unwrap());
        assert_eq!(
            Invite::parse(&format!("campfire:{payload}")).err(),
            Some(AdmissionFailure::InvitationSignatureInvalid)
        );
    }
}
