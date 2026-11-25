use super::*;
use crate::chat::direct_messages::compose_message;
use crate::networking::{
    contacts::{Command, Service, start, tests::ready},
    mode::EndpointMode,
};
use campfire_infrastructure::history::JsonHistory;
use iroh::{Endpoint, EndpointAddr};
use std::{fs, path::PathBuf, time::Duration};

fn fixture_root() -> Result<PathBuf> {
    Ok(crate::storage::initialize()?
        .settings
        .join("Diagnostics")
        .join(crate::identifiers::random_id()))
}

fn friend(address: EndpointAddr) -> Friend {
    Friend {
        name: "Друг".into(),
        address,
        room_peer: "synthetic-room-peer".into(),
        token: "synthetic-direct-chat-token".into(),
    }
}

fn next_direct(service: &Service) -> Result<DirectEvent> {
    let deadline = std::time::Instant::now() + Duration::from_secs(12);
    loop {
        let event = service
            .events
            .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))?;
        if let Event::Direct(event) = event {
            return Ok(event);
        }
    }
}

#[tokio::test]
async fn direct_delivery_requires_the_matching_receipt_and_a_durable_confirmation() -> Result<()> {
    use std::{cell::Cell, future::ready};

    let message = compose_message("Синтетическое подтверждение")?;
    for (receipt, fail_confirmation, expected, expected_writes) in [
        (Some("another-id"), false, Delivery::Pending, 1),
        (Some(message.id.as_str()), true, Delivery::Pending, 2),
        (Some(message.id.as_str()), false, Delivery::Delivered, 2),
    ] {
        let writes = Cell::new(0);
        let entry = deliver(
            message.clone(),
            |entry| {
                let write = writes.get() + 1;
                writes.set(write);
                let result = match write {
                    1 => {
                        assert_eq!(entry.delivery, Delivery::Pending);
                        Ok(entry)
                    }
                    _ => {
                        assert_eq!(entry.delivery, Delivery::Delivered);
                        if fail_confirmation {
                            Err(anyhow::anyhow!("synthetic confirmation write failure"))
                        } else {
                            Ok(entry)
                        }
                    }
                };
                ready(result)
            },
            |outgoing| {
                assert_eq!(writes.get(), 1);
                assert_eq!(outgoing, message);
                ready(receipt.map(str::to_owned))
            },
        )
        .await?;
        assert_eq!(entry.delivery, expected);
        assert_eq!(writes.get(), expected_writes);
    }
    Ok(())
}

#[test]
fn offline_direct_text_stays_pending_and_confirms_on_retry_with_the_same_id() -> Result<()> {
    let root = fixture_root()?;
    let sender_directory = root.join("sender");
    let receiver_directory = root.join("receiver");
    fs::create_dir_all(&sender_directory)?;
    fs::create_dir_all(&receiver_directory)?;
    let mode = EndpointMode::Loopback;
    let original_receiver = start(
        receiver_directory.clone(),
        "Receiver".into(),
        Vec::new(),
        mode,
    );
    let original_address = ready(&original_receiver);
    original_receiver.stop_and_wait()?;

    let sender = start(
        sender_directory.clone(),
        "Sender".into(),
        vec![friend(original_address.clone())],
        mode,
    );
    let sender_address = ready(&sender);
    let message = compose_message("Один и тот же идентификатор")?;
    let contact = original_address.id;
    let send = || {
        sender
            .commands
            .blocking_send(Command::SendDirectText {
                contact,
                message: message.clone(),
            })
            .is_ok()
    };
    assert!(send());
    let DirectEvent::Sent { entry, .. } = next_direct(&sender)? else {
        anyhow::bail!("Expected an outgoing message result");
    };
    assert_eq!(entry.unwrap().delivery, Delivery::Pending);
    assert_eq!(
        JsonHistory::new(sender_directory.join("DirectMessages"))
            .load(contact.as_bytes())
            .map_err(anyhow::Error::from_boxed)?[0]
            .delivery,
        Delivery::Pending
    );

    let receiver = start(
        receiver_directory.clone(),
        "Receiver".into(),
        vec![friend(sender_address.clone())],
        mode,
    );
    let receiver_address = ready(&receiver);
    assert_eq!(receiver_address.id, contact);
    assert!(
        sender
            .commands
            .blocking_send(Command::Friends(vec![friend(receiver_address)]))
            .is_ok()
    );
    assert!(send());
    let DirectEvent::Received { contact, entry } = next_direct(&receiver)? else {
        anyhow::bail!("Expected the incoming message");
    };
    assert_eq!(contact, sender_address.id);
    assert_eq!(entry.message, message);
    let DirectEvent::Sent { entry, .. } = next_direct(&sender)? else {
        anyhow::bail!("Expected the delivery confirmation");
    };
    assert_eq!(entry.unwrap().delivery, Delivery::Delivered);
    assert!(send());
    let DirectEvent::Sent { entry, .. } = next_direct(&sender)? else {
        anyhow::bail!("Expected the existing delivery confirmation");
    };
    assert_eq!(entry.unwrap().delivery, Delivery::Delivered);
    sender.stop_and_wait()?;
    receiver.stop_and_wait()?;
    assert_eq!(
        JsonHistory::new(receiver_directory.join("DirectMessages"))
            .load(sender_address.id.as_bytes())
            .map_err(anyhow::Error::from_boxed)?
            .len(),
        1
    );
    assert_eq!(
        JsonHistory::new(sender_directory.join("DirectMessages"))
            .load(original_address.id.as_bytes())
            .map_err(anyhow::Error::from_boxed)?
            .len(),
        1
    );
    Ok(())
}

#[test]
fn only_the_friend_can_send_and_duplicate_wire_messages_keep_one_record() -> Result<()> {
    let root = fixture_root()?;
    fs::create_dir_all(&root)?;
    let runtime = tokio::runtime::Runtime::new()?;
    let receiver = runtime.block_on(async {
        let mode = EndpointMode::Loopback;
        let sender = mode.builder()?.bind().await?;
        let unrelated_sender = mode.builder()?.bind().await?;
        let receiver = start(
            root.clone(),
            "Receiver".into(),
            vec![friend(sender.addr())],
            mode,
        );
        let recipient = friend(ready(&receiver));
        let message = compose_message("Повтор сетевой доставки")?;
        let unauthorized = Friend {
            token: "wrong-token".into(),
            ..recipient.clone()
        };
        let send = |endpoint: &Endpoint, friend: &Friend| {
            let endpoint = endpoint.clone();
            let friend = friend.clone();
            let message = message.clone();
            async move {
                protocol::exchange_contact_message(
                    &endpoint,
                    &friend,
                    protocol::ContactMessage::DirectText(message),
                )
                .await
            }
        };
        assert!(send(&sender, &unauthorized).await.is_err());
        assert!(send(&unrelated_sender, &recipient).await.is_err());
        for _ in 0..2 {
            let receipt = send(&sender, &recipient).await?;
            assert_eq!(receipt.direct_receipt.as_deref(), Some(message.id.as_str()));
        }
        assert!(matches!(
            next_direct(&receiver)?,
            DirectEvent::Received { .. }
        ));
        assert_eq!(
            JsonHistory::new(root.join("DirectMessages"))
                .load(sender.id().as_bytes())
                .map_err(anyhow::Error::from_boxed)?
                .len(),
            1
        );
        assert!(
            receiver
                .commands
                .send(Command::Friends(Vec::new()))
                .await
                .is_ok()
        );
        assert!(
            receiver
                .commands
                .send(Command::ReadDirectHistory(sender.id()))
                .await
                .is_ok()
        );
        let DirectEvent::History { entries, .. } = next_direct(&receiver)? else {
            anyhow::bail!("Expected the revoked history request");
        };
        assert!(entries.is_err());
        assert!(send(&sender, &recipient).await.is_err());
        sender.close().await;
        unrelated_sender.close().await;
        Ok::<_, anyhow::Error>(receiver)
    })?;
    receiver.stop_and_wait()
}
