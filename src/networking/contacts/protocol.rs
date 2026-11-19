use super::{ALPN, Friend};
use crate::call_states::CallSignal;
use crate::profile_presence::ProfilePresence;
use anyhow::{Result, ensure};
use iroh::{
    Endpoint, EndpointAddr,
    endpoint::{Connection, RecvStream, SendStream},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
#[derive(Serialize, Deserialize)]
pub(super) enum ContactMessage {
    Ping,
    Call(crate::networking::room::Invite),
    Answer(bool),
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
}
#[cfg(test)]
pub(super) async fn exchange_contact_message(
    endpoint: &Endpoint,
    friend: &Friend,
    body: ContactMessage,
) -> Result<ContactReply> {
    exchange_contact_message_with_profile(endpoint, friend, body, None, ProfilePresence::default())
        .await
}
pub(super) async fn exchange_contact_message_with_profile(
    endpoint: &Endpoint,
    friend: &Friend,
    body: ContactMessage,
    signal: Option<CallSignal>,
    presence: ProfilePresence,
) -> Result<ContactReply> {
    tokio::time::timeout(Duration::from_secs(3), async {
        let connection = endpoint.connect(friend.address.clone(), ALPN).await?;
        let result = exchange_on_connection(&connection, friend, body, signal, presence).await;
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
    let length = stream.read_u32().await? as usize;
    ensure!(length <= 16 * 1024, "Слишком большой пакет");
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes).await?;
    Ok(serde_json::from_slice(&bytes)?)
}
