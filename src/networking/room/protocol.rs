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
    pub fn encode(&self) -> Result<String> {
        Ok(format!(
            "campfire1:{}",
            URL_SAFE_NO_PAD.encode(serde_json::to_vec(self)?)
        ))
    }
    pub fn parse(text: &str) -> Result<Self> {
        ensure!(text.len() < 32_768, "Слишком длинное приглашение");
        let raw = text
            .trim()
            .strip_prefix("campfire1:")
            .context("Нужно приглашение campfire1:…")?;
        let invite: Self = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(raw)?)?;
        ensure!(
            matches!(invite.version, 1 | 2) && invite.secret.len() == 43,
            "Неизвестный формат приглашения"
        );
        Ok(invite)
    }
    pub fn room_id(&self) -> String {
        use sha2::{Digest, Sha256};
        format!("{:x}", Sha256::digest(self.secret.as_bytes()))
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
    pub voice: bool,
    pub muted: bool,
    pub deafened: bool,
    pub sharing: bool,
    pub speaking: bool,
    pub system_audio: bool,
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
    AdmissionRejected,
    SecureHello {
        secret: String,
        member: Member,
        permit: Option<super::admission::Permit>,
        grant: Option<super::admission::Permit>,
    },
    Hello {
        secret: String,
        member: Member,
    },
    Roster(Vec<Member>),
    Text(ChatMessage),
    Watch(bool),
    Presence(Presence),
    Contact(EndpointAddr),
    FriendRequest(crate::networking::contacts::Friend),
    FriendAccepted(crate::networking::contacts::Friend),
    FriendDeclined,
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
