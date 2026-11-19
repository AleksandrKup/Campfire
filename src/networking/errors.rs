use iroh::endpoint::{ConnectError, ConnectWithOptsError, ConnectingError, ConnectionError};

// TLS alert no_application_protocol, carried in the QUIC crypto-error range.
const NO_APPLICATION_PROTOCOL: u64 = 0x100 + 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConnectionFailure {
    IncompatibleVersion,
    TimedOut,
    NoRoute,
    Closed,
    Refused,
    LocalSessionClosed,
    SelfConnection,
    Authentication,
    Protocol,
    LocalNetworkUnavailable,
    PermissionDenied,
    Unavailable,
}

impl ConnectionFailure {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::IncompatibleVersion => {
                "Несовместимая версия протокола. Обновите Campfire на обоих ПК до одной сборки."
            }
            Self::TimedOut => {
                "Участник не ответил вовремя. Проверьте соединение и повторите подключение."
            }
            Self::NoRoute => {
                "Не удалось найти маршрут к участнику. Проверьте соединение и попросите свежее приглашение."
            }
            Self::Closed => "Связь с участником прервана. Повторите подключение.",
            Self::Refused => "Другая сторона отклонила соединение. Попробуйте подключиться позже.",
            Self::LocalSessionClosed => {
                "Сетевой сеанс завершён на этом ПК. Повторите подключение или перезапустите Campfire."
            }
            Self::SelfConnection => {
                "Нельзя подключиться к собственному ключу. Для связи нужен другой профиль Campfire."
            }
            Self::Authentication => {
                "Не удалось проверить участника или подпись допуска. Подключитесь заново через создателя комнаты."
            }
            Self::Protocol => {
                "Не удалось прочитать данные соединения. Проверьте приглашение и используйте одинаковую сборку Campfire."
            }
            Self::LocalNetworkUnavailable => {
                "Не удалось запустить сетевой сеанс. Проверьте доступ к сети и перезапустите Campfire."
            }
            Self::PermissionDenied => {
                "Windows запретила доступ к сети или данным Campfire. Проверьте права приложения и папки DataCampfire."
            }
            Self::Unavailable => {
                "Не удалось установить соединение. Проверьте доступность участника и повторите попытку."
            }
        }
    }
}

pub(crate) fn classify(error: &anyhow::Error) -> Option<ConnectionFailure> {
    let mut connection_error = false;
    let mut bind_error = false;
    for cause in error.chain() {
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
                ConnectionError::ConnectionClosed(error) if u64::from(error.error_code) == 2 => {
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
        if cause
            .downcast_ref::<tokio::time::error::Elapsed>()
            .is_some()
        {
            return Some(ConnectionFailure::TimedOut);
        }
        if cause.downcast_ref::<iroh::endpoint::BindError>().is_some() {
            bind_error = true;
        }
        if let Some(error) = cause.downcast_ref::<std::io::Error>() {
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
    } else {
        connection_error.then_some(ConnectionFailure::Unavailable)
    }
}

pub(crate) fn message(error: &anyhow::Error) -> String {
    // Campfire's domain errors already carry explicit Russian explanations.
    // Transport errors never expose their remote reason, endpoint or debug chain.
    classify(error).map_or_else(|| error.to_string(), |failure| failure.message().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn causes_survive_context_and_remote_reasons_are_not_shown() {
        let timeout =
            anyhow::Error::new(ConnectionError::TimedOut).context("private address 192.0.2.1:5000");
        assert_eq!(classify(&timeout), Some(ConnectionFailure::TimedOut));
        assert!(!message(&timeout).contains("192.0.2.1"));
        let mismatch = anyhow::Error::new(ConnectionError::VersionMismatch);
        assert_eq!(
            classify(&mismatch),
            Some(ConnectionFailure::IncompatibleVersion)
        );
        let malformed =
            anyhow::Error::new(serde_json::from_str::<serde_json::Value>("bad").unwrap_err());
        assert_eq!(classify(&malformed), Some(ConnectionFailure::Protocol));
        let denied = anyhow::anyhow!("Вход не подтверждён создателем комнаты");
        assert_eq!(message(&denied), "Вход не подтверждён создателем комнаты");
        for (alert, expected) in [
            (120, ConnectionFailure::IncompatibleVersion),
            (42, ConnectionFailure::Protocol),
        ] {
            let transport = iroh::endpoint::TransportError::new(
                iroh::endpoint::TransportErrorCode::crypto(alert),
                "secret remote reason 192.0.2.1".into(),
            );
            let error = anyhow::Error::new(ConnectionError::TransportError(transport));
            assert_eq!(classify(&error), Some(expected));
            assert!(!message(&error).contains("secret"));
        }
    }

    #[tokio::test]
    async fn missing_route_and_self_connection_are_distinguished() {
        let endpoint = crate::networking::room::loopback_endpoint_builder()
            .unwrap()
            .bind()
            .await
            .unwrap();
        let own = endpoint
            .connect(endpoint.addr(), b"campfire/test")
            .await
            .unwrap_err();
        assert_eq!(
            classify(&own.into()),
            Some(ConnectionFailure::SelfConnection)
        );
        let missing = iroh::EndpointAddr::new(iroh::SecretKey::generate().public());
        let error = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            endpoint.connect(missing, b"campfire/test"),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert_eq!(classify(&error.into()), Some(ConnectionFailure::NoRoute));
        endpoint.close().await;
    }

    #[tokio::test]
    async fn a_refused_connection_is_not_reported_as_a_version_mismatch() {
        let server = crate::networking::room::loopback_endpoint_builder()
            .unwrap()
            .alpns(vec![b"campfire/test".to_vec()])
            .bind()
            .await
            .unwrap();
        let client = crate::networking::room::loopback_endpoint_builder()
            .unwrap()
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

    #[tokio::test]
    async fn different_application_protocols_report_an_incompatible_build() {
        let server = crate::networking::room::loopback_endpoint_builder()
            .unwrap()
            .alpns(vec![b"campfire/test/older".to_vec()])
            .bind()
            .await
            .unwrap();
        let client = crate::networking::room::loopback_endpoint_builder()
            .unwrap()
            .bind()
            .await
            .unwrap();
        let address = server.addr();
        let (stop, stopping) = tokio::sync::oneshot::channel();
        let serving = tokio::spawn(async move {
            let incoming = server.accept().await.unwrap();
            let _ = incoming.await;
            let _ = stopping.await;
            server.close().await;
        });
        let error = client
            .connect(address, b"campfire/test/newer")
            .await
            .unwrap_err();
        let error = anyhow::Error::new(error).context("Connection to a synthetic peer failed");
        assert_eq!(
            classify(&error),
            Some(ConnectionFailure::IncompatibleVersion),
            "{error:#}"
        );
        stop.send(()).unwrap();
        client.close().await;
        serving.await.unwrap();
    }
}
