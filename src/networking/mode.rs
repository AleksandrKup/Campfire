use anyhow::Result;
use iroh::{Endpoint, RelayMode, endpoint::presets};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NetworkMode {
    #[default]
    Internet,
    #[serde(other)]
    LocalNetwork,
}

impl NetworkMode {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Internet => "Интернет: прямое соединение и relay",
            Self::LocalNetwork => "Локальная сеть / VPN: только прямое соединение",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EndpointMode {
    Internet,
    LocalNetwork,
    Loopback,
}

impl From<NetworkMode> for EndpointMode {
    fn from(mode: NetworkMode) -> Self {
        match mode {
            NetworkMode::Internet => Self::Internet,
            NetworkMode::LocalNetwork => Self::LocalNetwork,
        }
    }
}

// Preserve the existing explicit loopback argument of test/probe callers.
impl From<bool> for EndpointMode {
    fn from(loopback: bool) -> Self {
        if loopback {
            Self::Loopback
        } else {
            Self::Internet
        }
    }
}

impl EndpointMode {
    pub(crate) fn uses_external_services(self) -> bool {
        self == Self::Internet
    }

    pub(crate) fn is_loopback(self) -> bool {
        self == Self::Loopback
    }

    pub(crate) fn builder(self) -> Result<iroh::endpoint::Builder> {
        match self {
            Self::Internet => {
                use super::address_lookup::BoundedLookupBuilder;
                use iroh::address_lookup::{DnsAddressLookup, PkarrPublisher, PkarrResolver};
                // Preserve the N0 transport configuration and publisher. Only
                // bound resolver lifetimes so one stuck service cannot prevent
                // subsequent lookups after a remote endpoint changes address.
                let pkarr = BoundedLookupBuilder::new(PkarrResolver::n0_dns());
                let dns = BoundedLookupBuilder::new(DnsAddressLookup::n0_dns());
                #[cfg(test)]
                let (pkarr, dns) = (
                    pkarr.trace_resolver(super::reconnect_fixture::Resolver::Pkarr),
                    dns.trace_resolver(super::reconnect_fixture::Resolver::Dns),
                );
                Ok(Endpoint::builder(presets::N0)
                    .clear_address_lookup()
                    .address_lookup(PkarrPublisher::n0_dns())
                    .address_lookup(pkarr)
                    .address_lookup(dns))
            }
            Self::LocalNetwork => Ok(Endpoint::builder(presets::Minimal)
                .clear_address_lookup()
                .relay_mode(RelayMode::Disabled)),
            Self::Loopback => super::room::loopback_endpoint_builder(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn direct_mode_has_no_external_lookup_or_relay_and_can_connect_by_ip() -> Result<()> {
        const PROTOCOL: &[u8] = b"campfire/direct-mode-test";
        let first = EndpointMode::LocalNetwork
            .builder()?
            .alpns(vec![PROTOCOL.to_vec()])
            .bind()
            .await?;
        let second = EndpointMode::LocalNetwork.builder()?.bind().await?;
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
