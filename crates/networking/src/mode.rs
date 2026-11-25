use anyhow::Result;
use iroh::{Endpoint, RelayMode, endpoint::presets};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkMode {
    #[default]
    Internet,
    #[serde(other)]
    LocalNetwork,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndpointMode {
    LocalNetwork,
    Loopback,
}

impl From<NetworkMode> for EndpointMode {
    fn from(_: NetworkMode) -> Self {
        // Both stored settings predate direct-only room and contact transport.
        Self::LocalNetwork
    }
}

// Preserve the existing explicit loopback argument of test/probe callers.
impl From<bool> for EndpointMode {
    fn from(loopback: bool) -> Self {
        if loopback {
            Self::Loopback
        } else {
            Self::LocalNetwork
        }
    }
}

impl EndpointMode {
    pub fn is_loopback(self) -> bool {
        self == Self::Loopback
    }

    pub(crate) fn builder(self) -> Result<iroh::endpoint::Builder> {
        match self {
            Self::LocalNetwork => Ok(Endpoint::builder(presets::Minimal)
                .clear_address_lookup()
                .net_report_config(iroh::endpoint::NetReportConfig::minimal())
                .portmapper_config(iroh::endpoint::PortmapperConfig::Disabled)
                .relay_mode(RelayMode::Disabled)),
            Self::Loopback => super::room::loopback_endpoint_builder(),
        }
    }
}

#[cfg(feature = "test-support")]
pub(crate) mod tests {
    use super::*;

    pub(crate) async fn direct_mode_has_no_external_lookup_or_relay_and_can_connect_by_ip()
    -> Result<()> {
        const PROTOCOL: &[u8] = b"campfire/direct-mode-test";
        let first = EndpointMode::from(NetworkMode::Internet)
            .builder()?
            .alpns(vec![PROTOCOL.to_vec()])
            .bind()
            .await?;
        let second = EndpointMode::from(NetworkMode::LocalNetwork)
            .builder()?
            .bind()
            .await?;
        assert!(first.address_lookup()?.is_empty());
        assert!(second.address_lookup()?.is_empty());
        assert_eq!(first.addr().relay_urls().count(), 0);
        assert_eq!(second.addr().relay_urls().count(), 0);
        assert!(first.addr().ip_addrs().count() > 0);
        let result = tokio::time::timeout(std::time::Duration::from_secs(8), async {
            let incoming = async { first.accept().await.unwrap().await.unwrap() };
            let (accepted, connected) =
                tokio::join!(incoming, second.connect(first.addr(), PROTOCOL));
            let connected = connected?;
            let (writing, reading) = tokio::join!(
                async {
                    let mut stream = connected.open_uni().await?;
                    stream.write_all(b"direct-only").await?;
                    stream.finish()?;
                    Ok::<_, anyhow::Error>(())
                },
                async {
                    let mut stream = accepted.accept_uni().await?;
                    assert_eq!(stream.read_to_end(64).await?, b"direct-only");
                    Ok::<_, anyhow::Error>(())
                }
            );
            writing?;
            reading?;
            for connection in [&accepted, &connected] {
                assert_eq!(
                    super::super::connection_status::ConnectionStatus::sample(connection).route,
                    super::super::connection_status::Route::Direct
                );
            }
            Ok::<_, anyhow::Error>(())
        })
        .await;
        first.close().await;
        second.close().await;
        result??;
        Ok(())
    }
}
