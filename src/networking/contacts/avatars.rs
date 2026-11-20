use super::{
    ALPN, Event, Friend,
    protocol::{ContactMessage, ContactRequest, write_contact_message},
};
use crate::profile_avatar::{AvatarDigest, MAX_PNG_BYTES, ProfileAvatar};
use anyhow::{Result, ensure};
use iroh::{Endpoint, endpoint::SendStream};
use std::{sync::mpsc, time::Duration};
use tokio::io::AsyncWriteExt;

pub(super) fn fetch(
    endpoint: Endpoint,
    friend: Friend,
    digest: AvatarDigest,
    events: mpsc::Sender<Event>,
) {
    tokio::spawn(async move {
        let avatar = tokio::time::timeout(
            Duration::from_secs(4),
            fetch_on_connection(&endpoint, &friend, digest),
        )
        .await
        .ok()
        .and_then(Result::ok)
        .flatten();
        let _ = events.send(Event::Avatar {
            id: friend.address.id.to_string(),
            digest,
            avatar,
        });
    });
}

pub(super) async fn fetch_on_connection(
    endpoint: &Endpoint,
    friend: &Friend,
    digest: AvatarDigest,
) -> Result<Option<ProfileAvatar>> {
    let connection = endpoint.connect(friend.address.clone(), ALPN).await?;
    let (mut sender, mut receiver) = connection.open_bi().await?;
    write_contact_message(
        &mut sender,
        &ContactRequest {
            token: friend.token.clone(),
            body: ContactMessage::Avatar(digest),
            call_signal: None,
            presence: Default::default(),
        },
    )
    .await?;
    sender.finish()?;
    let payload = crate::networking::framing::read_payload(&mut receiver, MAX_PNG_BYTES).await?;
    connection.close(0u32.into(), b"done");
    if payload.is_empty() {
        return Ok(None);
    }
    let avatar = ProfileAvatar::from_png(payload)?;
    ensure!(avatar.digest() == digest, "Хеш аватара не совпал");
    Ok(Some(avatar))
}

pub(super) async fn send(
    sender: &mut SendStream,
    avatar: Option<ProfileAvatar>,
    digest: AvatarDigest,
) -> Result<()> {
    let bytes = avatar
        .as_ref()
        .filter(|avatar| avatar.digest() == digest)
        .map_or(&[][..], ProfileAvatar::png);
    sender.write_u32(bytes.len() as u32).await?;
    sender.write_all(bytes).await?;
    sender.finish()?;
    let _ = tokio::time::timeout(Duration::from_secs(1), sender.stopped()).await;
    Ok(())
}
