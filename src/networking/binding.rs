use super::mode::EndpointMode;
use anyhow::{Context, Result, ensure};
use iroh::{Endpoint, SecretKey, endpoint::BindOpts};
use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    net::{Ipv4Addr, Ipv6Addr},
    path::Path,
    time::Duration,
};

#[derive(Clone, Copy)]
pub(crate) enum ServiceKind {
    Room,
    Contacts,
}
impl ServiceKind {
    fn filename(self) -> &'static str {
        match self {
            Self::Room => "room-ports.json",
            Self::Contacts => "contacts-ports.json",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Room => "комнаты",
            Self::Contacts => "списка друзей",
        }
    }
    fn error(self, text: &str) -> ProfileBindingError {
        ProfileBindingError(format!("Сетевая служба {}: {text}", self.label()))
    }
}

#[derive(Debug)]
pub(crate) struct ProfileBindingError(String);
impl std::fmt::Display for ProfileBindingError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}
impl std::error::Error for ProfileBindingError {}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct SavedPorts {
    schema_version: u32,
    ipv4_port: u16,
    ipv6_port: Option<u16>,
}

fn load(path: &Path) -> Result<Option<SavedPorts>> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let mut bytes = Vec::new();
    file.take(4097).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 4096, "Invalid port configuration size");
    let ports: SavedPorts = serde_json::from_slice(&bytes)?;
    ensure!(
        ports.schema_version == 1 && ports.ipv4_port != 0 && ports.ipv6_port != Some(0),
        "Invalid port configuration"
    );
    Ok(Some(ports))
}

pub(crate) async fn bind_profile_endpoint(
    directory: &Path,
    identity: SecretKey,
    protocol: &'static [u8],
    mode: EndpointMode,
    service: ServiceKind,
) -> Result<Endpoint> {
    bind_with_protocols(directory, identity, vec![protocol.to_vec()], mode, service).await
}

pub(super) async fn bind_with_protocols(
    directory: &Path,
    identity: SecretKey,
    protocols: Vec<Vec<u8>>,
    mode: EndpointMode,
    service: ServiceKind,
) -> Result<Endpoint> {
    let adapter = super::vpn_bypass::active().map_err(|error| service.error(error))?;
    if mode != EndpointMode::LocalNetwork {
        let builder = mode.builder()?;
        let builder = if let Some(adapter) = adapter {
            bind_adapter(builder, adapter, 0, None)?
        } else {
            builder
        };
        return builder
            .secret_key(identity)
            .alpns(protocols)
            .bind()
            .await
            .with_context(|| {
                if adapter.is_some() {
                    service.error("QUIC недоступен через выбранный адаптер")
                } else {
                    service.error("не удалось запустить сетевое подключение")
                }
            });
    }
    let path = directory.join(service.filename());
    let saved = load(&path).context(
        service.error("не удалось прочитать сохранённые UDP-порты. Файл настройки не изменён."),
    )?;
    // A just-disconnected room may still be releasing its sockets. Retry briefly
    // at the same ports, never silently replace a saved address with a new one.
    let ipv4_port = saved.as_ref().map_or(0, |ports| ports.ipv4_port);
    let ipv6_port = saved.as_ref().and_then(|ports| ports.ipv6_port);
    let mut attempt = 0;
    let binding = loop {
        let builder = mode.builder()?;
        let builder = if let Some(adapter) = adapter {
            bind_adapter(builder, adapter, ipv4_port, ipv6_port)?
        } else {
            builder
                .clear_ip_transports()
                .bind_addr((Ipv4Addr::UNSPECIFIED, ipv4_port))?
                .bind_addr_with_opts(
                    (Ipv6Addr::UNSPECIFIED, ipv6_port.unwrap_or(0)),
                    BindOpts::default().set_is_required(ipv6_port.is_some()),
                )?
        };
        let builder = builder
            .secret_key(identity.clone())
            .alpns(protocols.clone());
        match builder.bind().await {
            Ok(endpoint) => break Ok(endpoint),
            Err(error) => {
                if saved.is_none() || attempt == 50 {
                    break Err(error);
                }
                attempt += 1;
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    };
    let endpoint = binding.with_context(|| {
        if adapter.is_some() {
            service.error("QUIC недоступен через выбранный адаптер. Проверьте адаптер и сохранённые UDP-порты.")
        } else {
            service.error("сохранённые UDP-порты заняты или недоступны. Освободите их и перезапустите Campfire; прежние порты сохранены.")
        }
    })?;
    let sockets = endpoint.bound_sockets();
    let ports = SavedPorts {
        schema_version: 1,
        ipv4_port: sockets
            .iter()
            .find(|address| address.is_ipv4())
            .context("No IPv4 socket")?
            .port(),
        ipv6_port: sockets
            .iter()
            .find(|address| address.is_ipv6())
            .map(|address| address.port())
            .or(ipv6_port),
    };
    if saved.as_ref() != Some(&ports) {
        let result = crate::storage::write_atomically(&path, &serde_json::to_vec_pretty(&ports)?);
        if let Err(error) = result {
            endpoint.close().await;
            return Err(error).context(service.error("не удалось сохранить UDP-порты в DataCampfire. Служба остановлена, чтобы не выдавать временный адрес за постоянный."));
        }
    }
    Ok(endpoint)
}

fn bind_adapter(
    builder: iroh::endpoint::Builder,
    adapter: &super::vpn_bypass::PhysicalInterface,
    ipv4_port: u16,
    ipv6_port: Option<u16>,
) -> Result<iroh::endpoint::Builder> {
    let builder = builder.clear_ip_transports().bind_addr_with_opts(
        (adapter.ipv4, ipv4_port),
        BindOpts::default().set_is_required(true),
    )?;
    match adapter.ipv6 {
        Some(ip) => Ok(builder.bind_addr_with_opts(
            (ip, ipv6_port.unwrap_or(0)),
            BindOpts::default().set_is_required(ipv6_port.is_some()),
        )?),
        None => Ok(builder),
    }
}

#[cfg(test)]
mod tests;

#[cfg(all(test, windows))]
#[tokio::test]
#[ignore = "Requires a connected physical adapter for the direct QUIC check"]
async fn selected_physical_adapter_carries_direct_quic() -> Result<()> {
    const ALPN: &[u8] = b"campfire/adapter-transport-test/1";
    let choice = super::vpn_bypass::connected_test_adapter()?;
    super::vpn_bypass::configure(Some(&choice));
    let adapter = super::vpn_bypass::active()
        .map_err(anyhow::Error::msg)?
        .context("VPN bypass inactive")?;
    println!("Pinned to physical adapter: {}", adapter.name);

    let builder = || bind_adapter(EndpointMode::LocalNetwork.builder()?, adapter, 0, None);
    let receiver = builder()?.alpns(vec![ALPN.to_vec()]).bind().await?;
    let sender = builder()?.bind().await?;
    ensure!(receiver.addr().relay_urls().next().is_none());
    ensure!(
        receiver
            .bound_sockets()
            .iter()
            .any(|address| address.ip() == adapter.ipv4)
    );
    let address = iroh::EndpointAddr::from_parts(
        receiver.id(),
        receiver
            .bound_sockets()
            .into_iter()
            .map(iroh::TransportAddr::Ip),
    );
    tokio::time::timeout(Duration::from_secs(12), async {
        let accepting = async {
            let connection = receiver
                .accept()
                .await
                .context("No incoming connection")?
                .await?;
            let mut stream = connection.accept_uni().await?;
            ensure!(stream.read_to_end(32).await? == b"Campfire");
            Ok::<_, anyhow::Error>(connection)
        };
        let sending = async {
            let connection = sender.connect(address, ALPN).await?;
            let mut stream = connection.open_uni().await?;
            stream.write_all(b"Campfire").await?;
            stream.finish()?;
            Ok::<_, anyhow::Error>(connection)
        };
        let (received, sent) = tokio::try_join!(accepting, sending)?;
        for connection in [received, sent] {
            use crate::networking::connection_status::{ConnectionStatus, Route};
            ensure!(ConnectionStatus::sample(&connection).route == Route::Direct);
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    tokio::join!(sender.close(), receiver.close());
    Ok(())
}
