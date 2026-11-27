use crate::networking::vpn_bypass;
use reqwest::{Client, ClientBuilder, Proxy};
use serde::Deserialize;
use std::{
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, copy_bidirectional},
    net::{TcpListener, TcpSocket, TcpStream},
    sync::Semaphore,
    task::JoinHandle,
    time::timeout,
};

pub(super) struct YoutubeRoute {
    address: SocketAddr,
    worker: JoinHandle<()>,
}

impl Drop for YoutubeRoute {
    fn drop(&mut self) {
        self.worker.abort();
    }
}

impl YoutubeRoute {
    pub(super) async fn start() -> anyhow::Result<Option<Self>> {
        let Some(interface) = vpn_bypass::active().map_err(anyhow::Error::msg)? else {
            return Ok(None);
        };
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let address = listener.local_addr()?;
        let resolver = Proxy::https(format!("http://{address}"))?;
        let dns = Client::builder()
            .no_proxy()
            .proxy(resolver)
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(4))
            .build()?;
        let slots = Arc::new(Semaphore::new(32));
        let worker = tokio::spawn(async move {
            let mut connections = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    Some(_) = connections.join_next(), if !connections.is_empty() => {}
                    connection = listener.accept() => {
                        let Ok((client, _)) = connection else { return };
                        let Ok(slot) = slots.clone().try_acquire_owned() else { continue };
                        let dns = dns.clone();
                        connections.spawn(async move {
                            let _slot = slot;
                            let _ = serve_tunnel(client, interface.ipv4, &dns).await;
                        });
                    }
                }
            }
        });
        Ok(Some(Self { address, worker }))
    }

    pub(super) fn configure(&self, builder: ClientBuilder) -> reqwest::Result<ClientBuilder> {
        Ok(builder.no_proxy().proxy(Proxy::https(self.proxy_url())?))
    }

    pub(super) fn proxy_url(&self) -> String {
        format!("http://{}", self.address)
    }
}

#[derive(Deserialize)]
struct DnsResponse {
    #[serde(rename = "Answer", default)]
    answers: Vec<DnsAnswer>,
}

#[derive(Deserialize)]
struct DnsAnswer {
    #[serde(rename = "type")]
    record_type: u16,
    data: String,
}

async fn connect_youtube(host: &str, source: Ipv4Addr, dns: &Client) -> anyhow::Result<TcpStream> {
    // Bootstrap with fixed resolver addresses. System DNS might follow the VPN.
    let addresses = if host == "dns.google" {
        vec![Ipv4Addr::new(8, 8, 8, 8), Ipv4Addr::new(8, 8, 4, 4)]
    } else {
        let response = dns
            .get(format!("https://dns.google/resolve?name={host}&type=A"))
            .send()
            .await?;
        let bytes = super::video_links::limited_body(response, 64 * 1024)
            .await
            .ok_or_else(|| io::Error::other("Invalid YouTube DNS response"))?;
        serde_json::from_slice::<DnsResponse>(&bytes)?
            .answers
            .into_iter()
            .filter(|record| record.record_type == 1)
            .filter_map(|record| record.data.parse::<Ipv4Addr>().ok())
            .filter(|address| public_address(*address))
            .take(8)
            .collect()
    };
    for address in addresses {
        let socket = TcpSocket::new_v4()?;
        noq_udp::outbound_interface::restrict(&socket, true, false)?;
        socket.bind(SocketAddr::V4(SocketAddrV4::new(source, 0)))?;
        if let Ok(Ok(stream)) = timeout(
            Duration::from_secs(2),
            socket.connect(SocketAddr::V4(SocketAddrV4::new(address, 443))),
        )
        .await
        {
            return Ok(stream);
        }
    }
    Err(io::Error::other("No direct route to YouTube").into())
}

fn public_address(address: Ipv4Addr) -> bool {
    let [first, second, ..] = address.octets();
    first != 0
        && first < 224
        && !(first == 100 && (64..=127).contains(&second))
        && !(first == 198 && (18..=19).contains(&second))
        && !address.is_private()
        && !address.is_loopback()
        && !address.is_link_local()
        && !address.is_documentation()
}

fn allowed_destination(request: &str) -> Option<&str> {
    let mut parts = request.split_ascii_whitespace();
    if parts.next()? != "CONNECT" {
        return None;
    }
    let host = parts.next()?.strip_suffix(":443")?;
    (matches!(
        host,
        "www.youtube.com"
            | "www.youtube-nocookie.com"
            | "i.ytimg.com"
            | "s.ytimg.com"
            | "jnn-pa.googleapis.com"
            | "youtubei.googleapis.com"
            | "dns.google"
    ) || host.strip_suffix(".googlevideo.com").is_some_and(|prefix| {
        !prefix.is_empty()
            && prefix
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    }))
    .then_some(host)
}

async fn serve_tunnel(client: TcpStream, source: Ipv4Addr, dns: &Client) -> anyhow::Result<()> {
    let mut client = BufReader::new(client);
    let mut headers = Vec::new();
    let read = async {
        let mut bounded = (&mut client).take(8192);
        while !headers.ends_with(b"\r\n\r\n") {
            if bounded.read_until(b'\n', &mut headers).await? == 0 {
                break;
            }
        }
        Ok::<_, io::Error>(())
    };
    timeout(Duration::from_secs(3), read).await??;
    let host = headers
        .ends_with(b"\r\n\r\n")
        .then(|| std::str::from_utf8(&headers).ok()?.lines().next())
        .flatten()
        .and_then(allowed_destination);
    let Some(host) = host else {
        client
            .write_all(b"HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n")
            .await?;
        return Ok(());
    };
    let mut upstream =
        match timeout(Duration::from_secs(8), connect_youtube(host, source, dns)).await {
            Ok(Ok(upstream)) => upstream,
            _ => {
                client
                    .write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n")
                    .await?;
                return Ok(());
            }
        };
    client
        .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
        .await?;
    copy_bidirectional(&mut client, &mut upstream).await?;
    Ok(())
}

#[cfg(test)]
#[test]
fn proxy_allows_only_https_destinations_needed_by_youtube() {
    for host in [
        "www.youtube.com",
        "i.ytimg.com",
        "rr1---sn-abc.googlevideo.com",
    ] {
        let request = format!("CONNECT {host}:443 HTTP/1.1");
        assert_eq!(allowed_destination(&request), Some(host));
    }
    for request in [
        "CONNECT example.org:443 HTTP/1.1",
        "CONNECT i.ytimg.com:80 HTTP/1.1",
        "CONNECT i.ytimg.com.example.org:443 HTTP/1.1",
        "CONNECT 127.0.0.1:443 HTTP/1.1",
        "CONNECT www.youtube.com@other.example:443 HTTP/1.1",
        "GET http://example.org/ HTTP/1.1",
    ] {
        assert_eq!(allowed_destination(request), None, "{request}");
    }
    assert!(public_address(Ipv4Addr::new(8, 8, 8, 8)));
    for address in [
        "127.0.0.1",
        "192.168.0.1",
        "100.64.0.1",
        "169.254.1.1",
        "224.0.0.1",
    ] {
        assert!(!public_address(address.parse().unwrap()));
    }
}
