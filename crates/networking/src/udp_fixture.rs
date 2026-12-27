use anyhow::Result;
use iroh::{
    Endpoint, EndpointAddr, TransportAddr,
    endpoint::{
        presets,
        transports::{CustomEndpoint, CustomSender, CustomTransport, RecvInfo, Transmit},
    },
};
use iroh_base::CustomAddr;
use n0_watcher::{Direct, Watchable};
use noq_udp::RecvMeta;
use std::{
    io::{self, IoSliceMut},
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
    task::{Context, Poll},
};
use tokio::{io::ReadBuf, net::UdpSocket};

mod queue;

pub use campfire_domain::voice_channels::{VoiceChannel, VoicePacketRoute, VoiceRoute};
pub use queue::ShapedUplink;
pub use queue::{LinkMetrics, LinkProfile, queue_drop_reasons_are_distinct};

const TRANSPORT_ID: u64 = 0x43414d50;

fn local_address(port: u16) -> CustomAddr {
    CustomAddr::from_parts(TRANSPORT_ID, &port.to_be_bytes())
}

fn socket_address(address: &CustomAddr) -> Option<SocketAddr> {
    if address.id() != TRANSPORT_ID {
        return None;
    }
    let encoded = address.data().try_into().ok()?;
    let port = u16::from_be_bytes(encoded);
    (port != 0).then(|| SocketAddr::from((Ipv4Addr::LOCALHOST, port)))
}

pub struct LoopbackNode {
    pub endpoint: Endpoint,
    pub address: EndpointAddr,
    pub uplink: Option<Arc<ShapedUplink>>,
    pub receive_buffer_bytes: usize,
    pub send_buffer_bytes: usize,
}

pub async fn bind_loopback(
    protocol: &[u8],
    profile: Option<LinkProfile>,
    system_socket_defaults: bool,
) -> Result<LoopbackNode> {
    let socket = Arc::new(UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await?);
    // The production iroh 1.4.2 transport asks netwatch 0.20.2 for 7 MiB
    // per socket buffer. An unconfigured loopback socket can drop bursts
    // outside the simulated queue. The kernel may cap the requested size.
    let options = socket2::SockRef::from(socket.as_ref());
    if !system_socket_defaults {
        const BUFFER_BYTES: usize = 7 << 20;
        options.set_recv_buffer_size(BUFFER_BYTES)?;
        options.set_send_buffer_size(BUFFER_BYTES)?;
    }
    let receive_buffer_bytes = options.recv_buffer_size()?;
    let send_buffer_bytes = options.send_buffer_size()?;
    let address = local_address(socket.local_addr()?.port());
    let uplink = profile.map(|profile| Arc::new(ShapedUplink::new(socket.clone(), profile)));
    let transport = LoopbackUdp {
        socket,
        address: address.clone(),
        watch: Watchable::new(vec![address.clone()]),
        uplink: uplink.clone(),
    };
    let endpoint = Endpoint::builder(presets::Minimal)
        .clear_ip_transports()
        .clear_relay_transports()
        .clear_address_lookup()
        .add_custom_transport(Arc::new(transport))
        .alpns(vec![protocol.to_vec()])
        .bind()
        .await?;
    let address = EndpointAddr::from_parts(endpoint.id(), [TransportAddr::Custom(address)]);
    Ok(LoopbackNode {
        endpoint,
        address,
        uplink,
        receive_buffer_bytes,
        send_buffer_bytes,
    })
}

#[derive(Clone, Debug)]
struct LoopbackUdp {
    socket: Arc<UdpSocket>,
    address: CustomAddr,
    watch: Watchable<Vec<CustomAddr>>,
    uplink: Option<Arc<ShapedUplink>>,
}

impl CustomTransport for LoopbackUdp {
    fn bind(&self) -> io::Result<Box<dyn CustomEndpoint>> {
        Ok(Box::new(self.clone()))
    }
}

impl CustomEndpoint for LoopbackUdp {
    fn watch_local_addrs(&self) -> Direct<Vec<CustomAddr>> {
        self.watch.watch()
    }

    fn create_sender(&self) -> Arc<dyn CustomSender> {
        Arc::new(self.clone())
    }

    fn poll_recv(
        &mut self,
        context: &mut Context<'_>,
        buffers: &mut [IoSliceMut<'_>],
        metadata: &mut [RecvMeta],
        addresses: &mut [RecvInfo],
    ) -> Poll<io::Result<usize>> {
        let Some(buffer) = buffers.first_mut() else {
            return Poll::Ready(Ok(0));
        };
        let mut packet = ReadBuf::new(buffer);
        let remote = std::task::ready!(self.socket.poll_recv_from(context, &mut packet))?;
        if !remote.ip().is_loopback() {
            return Poll::Ready(Err(io::Error::other("Expected a loopback UDP packet")));
        }
        let length = packet.filled().len();
        let mut meta = RecvMeta::default();
        meta.addr = remote;
        meta.len = length;
        meta.stride = length;
        metadata[0] = meta;
        addresses[0] = RecvInfo::new(local_address(remote.port()), Some(self.address.clone()));
        Poll::Ready(Ok(1))
    }
}

impl CustomSender for LoopbackUdp {
    fn is_valid_send_addr(&self, address: &CustomAddr) -> bool {
        socket_address(address).is_some()
    }

    fn poll_send(
        &self,
        context: &mut Context<'_>,
        destination: &CustomAddr,
        _source: Option<&CustomAddr>,
        transmit: &Transmit<'_>,
    ) -> Poll<io::Result<()>> {
        let Some(destination) = socket_address(destination) else {
            return Poll::Ready(Err(io::Error::other("Expected a loopback UDP destination")));
        };
        if transmit
            .segment_size
            .is_some_and(|size| size < transmit.contents.len())
        {
            return Poll::Ready(Err(io::Error::other("Expected one UDP datagram")));
        }
        if let Some(shaper) = &self.uplink {
            shaper.enqueue(destination, transmit.contents);
            return Poll::Ready(Ok(()));
        }
        let length = std::task::ready!(self.socket.poll_send_to(
            context,
            transmit.contents,
            destination
        ))?;
        if length != transmit.contents.len() {
            return Poll::Ready(Err(io::Error::other("Incomplete UDP datagram")));
        }
        Poll::Ready(Ok(()))
    }
}
