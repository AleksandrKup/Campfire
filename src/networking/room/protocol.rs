use super::MAX_CONTROL_PACKET_BYTES;
use crate::call_states::CallSignal;
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use iroh::{
    EndpointAddr,
    endpoint::{RecvStream, SendStream},
};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
#[derive(Clone, Serialize, Deserialize)]
pub struct Invite {
    pub validity: super::invitations::InvitationValidity,
    pub version: u8,
    pub host: EndpointAddr,
    pub secret: String,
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
        self.validate_signature()
    }
    pub fn encode(&self) -> Result<String> {
        self.validate()?;
        Ok(format!(
            "campfire2:{}",
            URL_SAFE_NO_PAD.encode(serde_json::to_vec(self)?)
        ))
    }
    pub fn parse(text: &str) -> Result<Self> {
        ensure!(text.len() < 32_768, "Слишком длинное приглашение");
        ensure!(
            !text.trim().starts_with("campfire1:"),
            "Приглашение устарело. Создайте новую комнату и отправьте новое приглашение"
        );
        let raw = text
            .trim()
            .strip_prefix("campfire2:")
            .context("Нужно приглашение campfire2:…")?;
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
#[serde(default)]
pub struct Presence {
    pub profile: crate::profile_presence::ProfilePresence,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    pub voice: bool,
    pub muted: bool,
    pub deafened: bool,
    pub sharing: bool,
    pub speaking: bool,
    pub system_audio: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) stream_viewers: Vec<iroh::EndpointId>,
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
    pub id: String,
    pub author: String,
    pub name: String,
    pub text: String,
    pub timestamp: u64,
    #[serde(default)]
    pub attachment: Option<crate::networking::files::Attachment>,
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
    AdmissionRejected {
        expired_invitation: bool,
    },
    InvitationUpdated(Invite),
    SecureHello {
        invitation: Box<Invite>,
        member: Member,
        permit: Option<super::admission::Permit>,
        grant: Option<super::admission::Permit>,
    },
    Roster(Vec<Member>),
    Text(ChatMessage),
    Watch(bool),
    Presence(Presence),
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
    let length = receive_stream.read_u32().await? as usize;
    ensure!(length <= MAX_CONTROL_PACKET_BYTES, "Слишком большой пакет");
    let mut bytes = vec![0; length];
    receive_stream.read_exact(&mut bytes).await?;
    Ok(serde_json::from_slice(&bytes)?)
}
