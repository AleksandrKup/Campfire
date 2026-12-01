use campfire_application::{
    network_settings::binding::ProfileBindingFailure,
    room::{
        admission::AdmissionFailure,
        notice::{ConnectionCause, ConnectionFailure},
    },
};
use iroh::endpoint::{ConnectError, ConnectWithOptsError, ConnectingError, ConnectionError};

// TLS alert no_application_protocol, carried in the QUIC crypto-error range.
const NO_APPLICATION_PROTOCOL: u64 = 0x100 + 120;
const CONNECTION_REFUSED: u64 = 0x02;

fn classify(error: &anyhow::Error) -> Option<ConnectionFailure> {
    let mut connection_error = false;
    let mut bind_error = false;
    let mut stream_error = false;
    let mut io_error = false;
    for cause in error.chain() {
        if cause.is::<tokio::time::error::Elapsed>() {
            return Some(ConnectionFailure::TimedOut);
        }
        if let Some(error) = cause.downcast_ref::<ConnectionError>() {
            return Some(match error {
                ConnectionError::VersionMismatch => ConnectionFailure::IncompatibleVersion,
                ConnectionError::TransportError(error)
                    if u64::from(error.code) == NO_APPLICATION_PROTOCOL =>
                {
                    ConnectionFailure::IncompatibleVersion
                }
                ConnectionError::ConnectionClosed(error)
                    if u64::from(error.error_code) == NO_APPLICATION_PROTOCOL =>
                {
                    ConnectionFailure::IncompatibleVersion
                }
                ConnectionError::ConnectionClosed(error)
                    if u64::from(error.error_code) == CONNECTION_REFUSED =>
                {
                    ConnectionFailure::Refused
                }
                ConnectionError::TimedOut => ConnectionFailure::TimedOut,
                ConnectionError::LocallyClosed => ConnectionFailure::LocalSessionClosed,
                ConnectionError::Reset
                | ConnectionError::ApplicationClosed(_)
                | ConnectionError::ConnectionClosed(_) => ConnectionFailure::Closed,
                ConnectionError::TransportError(_) => ConnectionFailure::Protocol,
                ConnectionError::CidsExhausted => ConnectionFailure::Unavailable,
            });
        }
        if let Some(error) = cause.downcast_ref::<ConnectWithOptsError>() {
            match error {
                ConnectWithOptsError::SelfConnect { .. } => {
                    return Some(ConnectionFailure::SelfConnection);
                }
                ConnectWithOptsError::NoAddress { .. } => return Some(ConnectionFailure::NoRoute),
                ConnectWithOptsError::EndpointClosed { .. }
                | ConnectWithOptsError::LocallyRejected { .. } => {
                    return Some(ConnectionFailure::LocalSessionClosed);
                }
                ConnectWithOptsError::InvalidAlpn { .. } => {
                    return Some(ConnectionFailure::Protocol);
                }
                _ => connection_error = true,
            }
        }
        if let Some(error) = cause.downcast_ref::<ConnectingError>() {
            match error {
                ConnectingError::HandshakeFailure { .. } => {
                    return Some(ConnectionFailure::Authentication);
                }
                ConnectingError::LocallyRejected { .. } => return Some(ConnectionFailure::Refused),
                _ => connection_error = true,
            }
        }
        if cause.downcast_ref::<ConnectError>().is_some() {
            connection_error = true;
        }
        if cause.downcast_ref::<iroh::SignatureError>().is_some() {
            return Some(ConnectionFailure::Authentication);
        }
        if cause.downcast_ref::<serde_json::Error>().is_some()
            || cause.downcast_ref::<base64::DecodeError>().is_some()
        {
            return Some(ConnectionFailure::Protocol);
        }
        if cause.downcast_ref::<iroh::endpoint::BindError>().is_some() {
            bind_error = true;
        }
        if cause.downcast_ref::<iroh::endpoint::ReadError>().is_some()
            || cause
                .downcast_ref::<iroh::endpoint::ReadExactError>()
                .is_some()
            || cause.downcast_ref::<iroh::endpoint::WriteError>().is_some()
            || cause
                .downcast_ref::<iroh::endpoint::ClosedStream>()
                .is_some()
        {
            stream_error = true;
        }
        if let Some(error) = cause.downcast_ref::<std::io::Error>() {
            io_error = true;
            match error.kind() {
                std::io::ErrorKind::PermissionDenied => {
                    return Some(ConnectionFailure::PermissionDenied);
                }
                std::io::ErrorKind::AddrInUse | std::io::ErrorKind::AddrNotAvailable => {
                    return Some(ConnectionFailure::LocalNetworkUnavailable);
                }
                std::io::ErrorKind::TimedOut => return Some(ConnectionFailure::TimedOut),
                std::io::ErrorKind::ConnectionRefused => return Some(ConnectionFailure::Refused),
                std::io::ErrorKind::ConnectionAborted
                | std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::UnexpectedEof => return Some(ConnectionFailure::Closed),
                _ => {}
            }
        }
    }
    if bind_error {
        Some(ConnectionFailure::LocalNetworkUnavailable)
    } else if stream_error {
        Some(ConnectionFailure::Protocol)
    } else if io_error {
        Some(ConnectionFailure::OperationFailed)
    } else {
        connection_error.then_some(ConnectionFailure::Unavailable)
    }
}

pub(crate) fn cause(error: &anyhow::Error) -> ConnectionCause {
    if let Some(failure) = error.downcast_ref::<ProfileBindingFailure>() {
        return ConnectionCause::Binding(failure.clone());
    }
    if let Some(failure) = error.downcast_ref::<AdmissionFailure>() {
        return ConnectionCause::Admission(*failure);
    }
    ConnectionCause::Transport(classify(error).unwrap_or(ConnectionFailure::OperationFailed))
}

#[cfg(feature = "test-support")]
pub(crate) mod tests {
    use super::*;
    use campfire_application::room::notice::{Notice, Operation};

    async fn incompatible_peer() -> (
        iroh::EndpointAddr,
        iroh::SecretKey,
        tokio::sync::oneshot::Sender<()>,
        tokio::task::JoinHandle<()>,
    ) {
        let identity = iroh::SecretKey::generate();
        let server = crate::room::loopback_endpoint_builder()
            .unwrap()
            .secret_key(identity.clone())
            .alpns(vec![b"campfire/test/incompatible".to_vec()])
            .bind()
            .await
            .unwrap();
        let address = server.addr();
        let (stop, mut stopping) = tokio::sync::oneshot::channel();
        let serving = tokio::spawn(async move {
            loop {
                tokio::select! {
                    incoming = server.accept() => {
                        let Some(incoming) = incoming else { break; };
                        tokio::spawn(async move { let _ = incoming.await; });
                    }
                    _ = &mut stopping => break,
                }
            }
            server.close().await;
        });
        (address, identity, stop, serving)
    }

    pub(crate) async fn incompatible_version_is_reported_for_room_join_and_friend_call() {
        use crate::room::Invite;
        let (address, identity, stop, serving) = incompatible_peer().await;
        let invite = Invite::create(address, "a".repeat(43), &identity).unwrap();
        assert_room_reports_version_mismatch(invite.clone()).await;
        assert_friend_call_reports_version_mismatch(invite).await;
        stop.send(()).unwrap();
        serving.await.unwrap();
    }

    async fn assert_room_reports_version_mismatch(invite: crate::room::Invite) {
        use crate::room::{self, Event};
        let directory = crate::storage::test_fixture_root().join(format!(
            "room-version-error-{}",
            crate::identifiers::random_id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let room = room::start(directory, "Synthetic guest".into(), Some(invite), true);
        tokio::task::spawn_blocking(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while std::time::Instant::now() < deadline {
                if let Ok(Event::Status(Notice::Connection(
                    Operation::Dial,
                    ConnectionCause::Transport(ConnectionFailure::IncompatibleVersion),
                ))) = room
                    .events
                    .recv_timeout(std::time::Duration::from_millis(100))
                {
                    return;
                }
            }
            panic!("Room did not report the version mismatch");
        })
        .await
        .unwrap();
    }

    async fn assert_friend_call_reports_version_mismatch(invite: crate::room::Invite) {
        use crate::contacts;
        let address = invite.host.clone();
        let directory = crate::storage::test_fixture_root().join(format!(
            "call-version-error-{}",
            crate::identifiers::random_id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let friend_id = address.id.to_string();
        let service = contacts::start(
            directory,
            "Synthetic caller".into(),
            vec![crate::contact_model::Friend {
                name: "Synthetic friend".into(),
                address,
                room_peer: String::new(),
                token: "a".repeat(43),
            }],
            true,
        );
        service
            .commands
            .send(contacts::Command::Call {
                channel: crate::voice_channels::VoiceChannel::General,
                friend: friend_id,
                invite: Box::new(invite),
                call_id: Some(crate::identifiers::random_id()),
            })
            .await
            .unwrap();
        tokio::task::spawn_blocking(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            let mut failed = false;
            let mut explained = false;
            while std::time::Instant::now() < deadline {
                match service
                    .events
                    .recv_timeout(std::time::Duration::from_millis(100))
                {
                    Ok(contacts::Event::Status(Notice::Connection(
                        Operation::Call,
                        ConnectionCause::Transport(ConnectionFailure::IncompatibleVersion),
                    ))) => explained = true,
                    Ok(contacts::Event::CallFailed { .. }) => failed = true,
                    _ => {}
                }
                if failed && explained {
                    return;
                }
            }
            panic!("Friend call did not report both failure and its cause");
        })
        .await
        .unwrap();
    }

    pub(crate) async fn causes_survive_context_and_remote_reasons_are_not_shown() {
        let elapsed = tokio::time::timeout(std::time::Duration::ZERO, std::future::pending::<()>())
            .await
            .unwrap_err();
        let timeout = anyhow::Error::new(elapsed).context("private route 192.0.2.1:5000");
        assert_eq!(
            cause(&timeout),
            ConnectionCause::Transport(ConnectionFailure::TimedOut)
        );
        let timeout =
            anyhow::Error::new(ConnectionError::TimedOut).context("private address 192.0.2.1:5000");
        assert_eq!(
            cause(&timeout),
            ConnectionCause::Transport(ConnectionFailure::TimedOut)
        );
        let unexpected_io = anyhow::Error::new(std::io::Error::other(
            "private path and remote address 192.0.2.1",
        ));
        assert_eq!(
            cause(&unexpected_io),
            ConnectionCause::Transport(ConnectionFailure::OperationFailed)
        );
        let mismatch = anyhow::Error::new(ConnectionError::VersionMismatch);
        assert_eq!(
            classify(&mismatch),
            Some(ConnectionFailure::IncompatibleVersion)
        );
        let malformed =
            anyhow::Error::new(serde_json::from_str::<serde_json::Value>("bad").unwrap_err());
        assert_eq!(classify(&malformed), Some(ConnectionFailure::Protocol));
        let denied = malformed.context(AdmissionFailure::InvitationExpired);
        assert_eq!(
            cause(&denied),
            ConnectionCause::Admission(AdmissionFailure::InvitationExpired)
        );
        assert_eq!(
            cause(&anyhow::anyhow!(
                "private path and remote address 192.0.2.1"
            )),
            ConnectionCause::Transport(ConnectionFailure::OperationFailed)
        );
        for (alert, expected) in [
            (120, ConnectionFailure::IncompatibleVersion),
            (42, ConnectionFailure::Protocol),
        ] {
            let transport = iroh::endpoint::TransportError::new(
                iroh::endpoint::TransportErrorCode::crypto(alert),
                "secret remote reason 192.0.2.1".into(),
            );
            let error = anyhow::Error::new(ConnectionError::TransportError(transport));
            assert_eq!(cause(&error), ConnectionCause::Transport(expected));
        }
    }

    pub(crate) async fn transport_errors_distinguish_refusal_missing_routes_and_self_connection() {
        let client = crate::room::loopback_endpoint_builder()
            .unwrap()
            .bind()
            .await
            .unwrap();
        let own = client
            .connect(client.addr(), b"campfire/test")
            .await
            .unwrap_err();
        assert_eq!(
            classify(&own.into()),
            Some(ConnectionFailure::SelfConnection)
        );
        let missing = iroh::EndpointAddr::new(iroh::SecretKey::generate().public());
        let error = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            client.connect(missing, b"campfire/test"),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert_eq!(classify(&error.into()), Some(ConnectionFailure::NoRoute));

        let server = crate::room::loopback_endpoint_builder()
            .unwrap()
            .alpns(vec![b"campfire/test".to_vec()])
            .bind()
            .await
            .unwrap();
        let address = server.addr();
        let (stop, stopping) = tokio::sync::oneshot::channel();
        let serving = tokio::spawn(async move {
            server.accept().await.unwrap().refuse();
            let _ = stopping.await;
            server.close().await;
        });
        let error = client.connect(address, b"campfire/test").await.unwrap_err();
        assert_eq!(classify(&error.into()), Some(ConnectionFailure::Refused));
        stop.send(()).unwrap();
        client.close().await;
        serving.await.unwrap();
    }
}
