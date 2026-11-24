use super::*;
use crate::networking::mode::{EndpointMode, NetworkMode};

#[test]
fn direct_contact_service_authenticates_presence_and_calls_without_external_services() -> Result<()>
{
    let root = crate::storage::test_fixture_root().join(format!(
        "direct-contacts-{}",
        crate::networking::room::random_id()
    ));
    std::fs::create_dir_all(&root)?;
    let presence = ProfilePresence {
        mode: crate::profile_presence::PresenceMode::Away,
        status: "В локальной сети".into(),
        activity: Some("Synthetic game".into()),
    };
    let avatar = ProfileAvatar::solid_for_test([88, 139, 210, 255]);
    let digest = avatar.digest();
    let service = start(
        root.clone(),
        Profile {
            name: "Receiver".into(),
            presence: presence.clone(),
            avatar: Some(avatar.clone()),
        },
        vec![],
        NetworkMode::LocalNetwork,
    );
    let address = super::tests::ready(&service);
    assert_eq!(address.relay_urls().count(), 0);
    assert!(address.ip_addrs().count() > 0);
    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let endpoint = EndpointMode::LocalNetwork.builder()?.bind().await?;
        let recipient = Friend {
            name: "Receiver".into(),
            address,
            room_peer: "synthetic-room-peer".into(),
            token: "synthetic-direct-token".into(),
        };
        service
            .commands
            .send(Command::Friends(vec![Friend {
                name: "Sender".into(),
                address: endpoint.addr(),
                room_peer: "synthetic-sender".into(),
                token: recipient.token.clone(),
            }]))
            .await?;
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            if let Ok(reply) =
                exchange_contact_message(&endpoint, &recipient, ContactMessage::Ping).await
            {
                assert_eq!(reply.presence, presence);
                assert_eq!(reply.address.relay_urls().count(), 0);
                assert_eq!(reply.avatar_digest, Some(digest));
                break;
            }
            ensure!(
                Instant::now() < deadline,
                "Direct contact authorization timeout"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        service.commands.send(Command::NetworkChanged).await?;
        let resumed_presence = ProfilePresence {
            status: "После возобновления".into(),
            ..presence.clone()
        };
        service
            .commands
            .send(Command::Profile(Profile {
                name: "Receiver".into(),
                presence: resumed_presence.clone(),
                avatar: Some(avatar.clone()),
            }))
            .await?;
        let resumed_deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let reply =
                exchange_contact_message(&endpoint, &recipient, ContactMessage::Ping).await?;
            if reply.presence == resumed_presence {
                break;
            }
            ensure!(
                Instant::now() < resumed_deadline,
                "Contact service did not process resume and profile update"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let mut unauthorized = recipient.clone();
        unauthorized.token = "wrong-token".into();
        assert!(
            exchange_contact_message(&endpoint, &unauthorized, ContactMessage::Ping)
                .await
                .is_err()
        );
        assert_eq!(
            avatars::fetch_on_connection(
                &ContactEndpoint::dedicated(&endpoint),
                &recipient,
                digest
            )
            .await?,
            Some(avatar),
        );
        assert!(
            avatars::fetch_on_connection(
                &ContactEndpoint::dedicated(&endpoint),
                &recipient,
                [0; 32]
            )
            .await?
            .is_none()
        );
        assert!(
            avatars::fetch_on_connection(
                &ContactEndpoint::dedicated(&endpoint),
                &unauthorized,
                digest
            )
            .await
            .is_err()
        );
        let outsider = EndpointMode::LocalNetwork.builder()?.bind().await?;
        assert!(
            avatars::fetch_on_connection(
                &ContactEndpoint::dedicated(&outsider),
                &recipient,
                digest
            )
            .await
            .is_err()
        );
        outsider.close().await;
        let key = SecretKey::generate();
        let invitation =
            crate::networking::room::Invite::create(key.public().into(), "x".repeat(43), &key)?;
        exchange_contact_message(&endpoint, &recipient, ContactMessage::Call(invitation)).await?;
        let event =
            super::tests::matching_event(&service, |event| matches!(event, Event::Call { .. }));
        assert!(matches!(event, Event::Call { name, .. } if name == "Sender"));
        endpoint.close().await;
        Ok::<_, anyhow::Error>(())
    })?;
    service.stop_and_wait()?;
    drop(service);
    assert!(root.starts_with(crate::storage::test_fixture_root()));
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn saved_friend_address_authenticates_after_contact_service_restart() -> Result<()> {
    let root = crate::storage::test_fixture_root().join(format!(
        "direct-contact-restart-{}",
        crate::networking::room::random_id()
    ));
    std::fs::create_dir_all(&root)?;
    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let client = EndpointMode::LocalNetwork.builder()?.bind().await?;
        let friend = Friend {
            name: "Sender".into(),
            address: client.addr(),
            room_peer: "synthetic-room".into(),
            token: "synthetic-restart-token".into(),
        };
        let service = start(
            root.clone(),
            "Receiver".into(),
            vec![friend.clone()],
            NetworkMode::LocalNetwork,
        );
        let saved_address = super::tests::ready(&service);
        let recipient = Friend {
            name: "Receiver".into(),
            address: saved_address.clone(),
            room_peer: "synthetic-receiver".into(),
            token: friend.token.clone(),
        };
        exchange_contact_message(&client, &recipient, ContactMessage::Ping).await?;
        tokio::task::block_in_place(|| service.stop_and_wait())?;
        drop(service);
        let restarted = start(
            root.clone(),
            "Receiver restarted".into(),
            vec![friend],
            NetworkMode::LocalNetwork,
        );
        let current = super::tests::ready(&restarted);
        assert_eq!(current.id, saved_address.id);
        // Intentionally use the persisted old address, not the new Ready value.
        let reply = exchange_contact_message(&client, &recipient, ContactMessage::Ping).await?;
        assert_eq!(reply.name, "Receiver restarted");
        tokio::task::block_in_place(|| restarted.stop_and_wait())?;
        drop(restarted);
        client.close().await;
        Ok::<_, anyhow::Error>(())
    })?;
    assert!(root.starts_with(crate::storage::test_fixture_root()));
    std::fs::remove_dir_all(root)?;
    Ok(())
}
