use super::{ContactEndpoint, Friend};
use crate::call_states::CallSignal;
use crate::profile_presence::ProfilePresence;
use anyhow::{Result, ensure};
use campfire_domain::chat::direct_messages::Message;
use campfire_infrastructure::profile_avatar::AvatarDigest;
use iroh::{
    EndpointAddr,
    endpoint::{Connection, RecvStream, SendStream},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
#[derive(Serialize, Deserialize)]
pub(super) enum ContactMessage {
    Ping,
    Avatar(AvatarDigest),
    Call(crate::room::Invite),
    CallInChannel {
        invite: crate::room::Invite,
        channel: crate::voice_channels::VoiceChannel,
    },
    Answer(bool),
    DirectText(Message),
}
#[derive(Serialize, Deserialize)]
pub(super) struct ContactRequest {
    pub(super) token: String,
    pub(super) body: ContactMessage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) call_signal: Option<CallSignal>,
    #[serde(default)]
    pub(super) presence: ProfilePresence,
}
#[derive(Serialize, Deserialize)]
pub(super) struct ContactReply {
    #[serde(default)]
    pub(super) structured_calls: bool,
    pub(super) name: String,
    #[serde(rename = "addr")]
    pub(super) address: EndpointAddr,
    #[serde(default)]
    pub(super) presence: ProfilePresence,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) direct_receipt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) avatar_digest: Option<AvatarDigest>,
}
#[cfg(feature = "test-support")]
pub(super) async fn exchange_contact_message(
    endpoint: &iroh::Endpoint,
    friend: &Friend,
    body: ContactMessage,
) -> Result<ContactReply> {
    exchange_contact_message_with_profile(
        &ContactEndpoint::dedicated(endpoint),
        friend,
        body,
        None,
        ProfilePresence::default(),
    )
    .await
}
pub(super) async fn exchange_contact_message_with_profile(
    endpoint: &ContactEndpoint,
    friend: &Friend,
    body: ContactMessage,
    signal: Option<CallSignal>,
    presence: ProfilePresence,
) -> Result<ContactReply> {
    let deadline = if matches!(&body, ContactMessage::DirectText(_)) {
        Duration::from_secs(8)
    } else {
        Duration::from_secs(3)
    };
    tokio::time::timeout(deadline, async {
        let connection = endpoint.connect(friend).await?;
        let result = exchange_on_connection(&connection, friend, body, signal, presence).await;
        if result.is_ok() {
            endpoint.observe_contact(&connection);
        }
        connection.close(0u32.into(), b"done");
        result
    })
    .await?
}
async fn exchange_on_connection(
    connection: &Connection,
    friend: &Friend,
    body: ContactMessage,
    signal: Option<CallSignal>,
    presence: ProfilePresence,
) -> Result<ContactReply> {
    let (mut send_stream, mut receive_stream) = connection.open_bi().await?;
    write_contact_message(
        &mut send_stream,
        &ContactRequest {
            token: friend.token.clone(),
            body,
            call_signal: signal,
            presence: presence.for_contacts(),
        },
    )
    .await?;
    send_stream.finish()?;
    let mut reply: ContactReply = read_contact_message(&mut receive_stream).await?;
    ensure!(
        reply.address.id == friend.address.id,
        "Идентичность друга не совпала"
    );
    reply.presence = reply.presence.for_contacts();
    Ok(reply)
}
pub(super) async fn write_contact_message<T: Serialize>(
    stream: &mut SendStream,
    value: &T,
) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    ensure!(bytes.len() <= 16 * 1024, "Слишком большой пакет");
    stream.write_u32(bytes.len() as u32).await?;
    stream.write_all(&bytes).await?;
    Ok(())
}
pub(super) async fn read_contact_message<T: DeserializeOwned>(
    stream: &mut RecvStream,
) -> Result<T> {
    super::super::framing::read_json_packet(stream, 16 * 1024).await
}

#[cfg(feature = "test-support")]
pub(crate) mod mutation_tests {
    use super::*;
    async fn exercise(cases: usize) {
        let request = ContactRequest {
            token: "synthetic-token".into(),
            body: ContactMessage::Ping,
            call_signal: None,
            presence: ProfilePresence::default(),
        };
        let mut seeds = vec![
            serde_json::to_vec(&request).unwrap(),
            br#"{"token":"t","body":{"Answer":true}}"#.to_vec(),
        ];
        seeds.push(format!("{}0{}", "[".repeat(140), "]".repeat(140)).into_bytes());
        super::super::super::framing::exercise_json_corpus::<ContactRequest>(
            seeds,
            16 * 1024,
            cases,
            0xca6f_2001,
        )
        .await;
    }

    pub(crate) async fn contact_frame_mutations_keep_json_and_size_boundaries() {
        exercise(5_000).await;
    }

    pub(crate) async fn extended_contact_parser_mutation_campaign() {
        exercise(100_000).await;
    }
}
