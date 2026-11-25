use super::*;
use campfire_application::network_settings::LocalEndpoint;
use campfire_application::room::notice::{ConnectionCause, Notice, Operation};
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
        let bytes = std::fs::read(fixture.0.join(filename(service)))?;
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
        assert_eq!(std::fs::read(fixture.0.join(filename(service)))?, bytes);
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
    let path = fixture.0.join(filename(ServiceKind::Room));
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
    assert_eq!(
        crate::errors::cause(&error),
        ConnectionCause::Binding(ProfileBindingFailure {
            service: ServiceKind::Room,
            reason: BindingReason::SavedPortsUnavailable,
        }),
    );
    assert_eq!(std::fs::read(&path)?, bytes);
    drop(occupied);

    let missing_directory = fixture.0.join("missing");
    let error = bind_profile_endpoint(
        &missing_directory,
        SecretKey::generate(),
        PROTOCOL,
        EndpointMode::LocalNetwork,
        ServiceKind::Contacts,
    )
    .await
    .unwrap_err();
    assert_eq!(
        crate::errors::cause(&error),
        ConnectionCause::Binding(ProfileBindingFailure {
            service: ServiceKind::Contacts,
            reason: BindingReason::SavePortsFailed,
        }),
    );
    assert!(!missing_directory.exists());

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
        assert_eq!(
            crate::errors::cause(&error),
            ConnectionCause::Binding(ProfileBindingFailure {
                service: ServiceKind::Room,
                reason: BindingReason::SavedPortsUnreadable,
            }),
        );
        assert_eq!(std::fs::read(&path)?, bytes);
    }
    // In regular desktop mode contacts bind the socket on behalf of the room.
    let mut contacts = crate::contacts::start_shared(
        fixture.0.clone(),
        "Fixture".into(),
        Vec::new(),
        EndpointMode::LocalNetwork,
        std::sync::Arc::new(campfire_infrastructure::history::JsonHistory::new(
            fixture.0.join("DirectMessages"),
        )),
        crate::test_support::identity_store(),
    );
    let failure = ProfileBindingFailure {
        service: ServiceKind::Room,
        reason: BindingReason::SavedPortsUnreadable,
    };
    let expected = ConnectionCause::Binding(failure.clone());
    let crate::contacts::Event::Status(notice) =
        contacts.events.recv_timeout(Duration::from_secs(5))?
    else {
        anyhow::bail!("Expected the contacts worker to report the invalid room port configuration");
    };
    assert_eq!(
        notice,
        Notice::Connection(Operation::Contacts, expected.clone())
    );
    // A room opened after the failed worker exits still gets its specific cause.
    contacts.stop_and_wait()?;
    let shared = contacts
        .shared_endpoint
        .as_mut()
        .context("Expected shared endpoint")?;
    assert_eq!(shared.network_status().0, LocalEndpoint::Failed(failure));
    let (unpublished, _publisher) = crate::shared_endpoint::SharedEndpoint::new();
    assert_eq!(unpublished.network_status().0, LocalEndpoint::Unpublished);
    let (_stop, mut shutdown) = tokio::sync::watch::channel(false);
    let error = shared
        .open_room(&mut shutdown)
        .await
        .err()
        .context("Expected a binding failure")?;
    assert_eq!(crate::errors::cause(&error), expected);
    Ok(())
}
