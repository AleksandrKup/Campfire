use super::*;
use std::path::PathBuf;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = crate::storage::test_fixture_root()
            .join(format!("direct-ports-{}", crate::identifiers::random_id()));
        std::fs::create_dir_all(&root).unwrap();
        Self(root)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        assert!(self.0.starts_with(crate::storage::test_fixture_root()));
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) async fn both_profile_services_accept_the_saved_address_after_rebinding_the_same_key()
-> Result<()> {
    const PROTOCOL: &[u8] = b"campfire/saved-port-test";
    let fixture = Fixture::new();
    for service in [ServiceKind::Room, ServiceKind::Contacts] {
        let identity = SecretKey::generate();
        let endpoint = bind_profile_endpoint(
            &fixture.0,
            identity.clone(),
            PROTOCOL,
            EndpointMode::LocalNetwork,
            service,
        )
        .await?;
        let saved_address = endpoint.addr();
        let bytes = std::fs::read(fixture.0.join(service.filename()))?;
        endpoint.close().await;
        drop(endpoint);
        let restarted = bind_profile_endpoint(
            &fixture.0,
            identity,
            PROTOCOL,
            EndpointMode::LocalNetwork,
            service,
        )
        .await?;
        assert_eq!(std::fs::read(fixture.0.join(service.filename()))?, bytes);
        assert_eq!(restarted.addr().id, saved_address.id);
        let client = EndpointMode::LocalNetwork.builder()?.bind().await?;
        let result = tokio::time::timeout(Duration::from_secs(8), async {
            let accept = async { restarted.accept().await.unwrap().await.unwrap() };
            let (accepted, connected) =
                tokio::join!(accept, client.connect(saved_address.clone(), PROTOCOL));
            let connected = connected?;
            assert_eq!(connected.remote_id(), saved_address.id);
            assert_eq!(accepted.remote_id(), client.id());
            Ok::<_, anyhow::Error>(())
        })
        .await;
        client.close().await;
        restarted.close().await;
        result??;
    }
    Ok(())
}

pub(crate) async fn occupied_ports_and_unreadable_or_future_configuration_never_silently_change_address()
-> Result<()> {
    const PROTOCOL: &[u8] = b"campfire/occupied-port-test";
    let fixture = Fixture::new();
    let occupied = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    let ports = SavedPorts {
        schema_version: 1,
        ipv4_port: occupied.local_addr()?.port(),
        ipv6_port: None,
    };
    let path = fixture.0.join(ServiceKind::Room.filename());
    let bytes = serde_json::to_vec(&ports)?;
    std::fs::write(&path, &bytes)?;
    let error = bind_profile_endpoint(
        &fixture.0,
        SecretKey::generate(),
        PROTOCOL,
        EndpointMode::LocalNetwork,
        ServiceKind::Room,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        crate::errors::cause(&error),
        campfire_application::room::notice::ConnectionCause::Reported(detail)
            if detail.contains("UDP-порты заняты или недоступны")
    ));
    assert_eq!(std::fs::read(&path)?, bytes);
    drop(occupied);
    for bytes in [
        b"broken".as_slice(),
        br#"{"schema_version":2,"ipv4_port":43210,"ipv6_port":null}"#.as_slice(),
    ] {
        std::fs::write(&path, bytes)?;
        let error = bind_profile_endpoint(
            &fixture.0,
            SecretKey::generate(),
            PROTOCOL,
            EndpointMode::LocalNetwork,
            ServiceKind::Room,
        )
        .await
        .unwrap_err();
        assert!(matches!(
            crate::errors::cause(&error),
            campfire_application::room::notice::ConnectionCause::Reported(detail)
                if detail.contains("не удалось прочитать")
        ));
        assert_eq!(std::fs::read(&path)?, bytes);
    }
    Ok(())
}
