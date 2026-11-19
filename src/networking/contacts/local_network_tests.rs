use super::*;
use crate::networking::mode::{EndpointMode, NetworkMode};

#[test]
fn direct_contact_service_authenticates_presence_and_calls_without_external_services() -> Result<()>
{
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!(
            "direct-contacts-{}",
            crate::networking::room::random_id()
        ));
    std::fs::create_dir_all(&root)?;
    let presence = ProfilePresence {
        mode: crate::profile_presence::PresenceMode::Away,
        status: "В локальной сети".into(),
    };
    let service = start(
        root.clone(),
        Profile {
            name: "Receiver".into(),
            presence: presence.clone(),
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
                break;
            }
            ensure!(
                Instant::now() < deadline,
                "Direct contact authorization timeout"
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
    drop(service);
    assert!(root.starts_with(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target")));
    std::fs::remove_dir_all(root)?;
    Ok(())
}
