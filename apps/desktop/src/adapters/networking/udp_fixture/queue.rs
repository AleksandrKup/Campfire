use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{net::UdpSocket, sync::Notify, task::JoinHandle, time::Instant};

const MAX_PENDING_DATAGRAMS: usize = 1024;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct LinkProfile {
    pub(crate) uplink_mbps: u32,
    pub(crate) delay_ms: u64,
    pub(crate) queue_ms: u64,
    pub(crate) drop_every: u64,
    pub(crate) reorder_every: u64,
    pub(crate) reorder_delay_ms: u64,
}

impl Default for LinkProfile {
    fn default() -> Self {
        Self {
            uplink_mbps: 4,
            delay_ms: 15,
            queue_ms: 150,
            drop_every: 0,
            reorder_every: 0,
            reorder_delay_ms: 0,
        }
    }
}

impl LinkProfile {
    pub(crate) fn validate(self) -> Result<()> {
        ensure!(
            (1..=1000).contains(&self.uplink_mbps),
            "Invalid uplink_mbps"
        );
        ensure!(self.delay_ms <= 1000, "Invalid delay_ms");
        ensure!((1..=2000).contains(&self.queue_ms), "Invalid queue_ms");
        ensure!(
            self.drop_every != 1,
            "drop_every must be zero or at least two"
        );
        ensure!(
            (self.reorder_every == 0 && self.reorder_delay_ms == 0)
                || (self.reorder_every >= 2 && (1..=1000).contains(&self.reorder_delay_ms)),
            "Supply both reorder_every and reorder_delay_ms"
        );
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub(crate) struct LinkMetrics {
    pub(crate) forwarded_datagrams: u64,
    pub(crate) forwarded_bytes: u64,
    pub(crate) dropped_by_profile: u64,
    pub(crate) dropped_by_queue: u64,
    pub(crate) reordered_datagrams: u64,
    pub(crate) send_errors: u64,
}

#[derive(Debug)]
struct Datagram {
    destination: SocketAddr,
    bytes: Box<[u8]>,
}

#[derive(Debug)]
struct Queue {
    next_transmission: Instant,
    next_sequence: u64,
    largest_forwarded_sequence: u64,
    pending: BTreeMap<(Instant, u64), Datagram>,
    metrics: LinkMetrics,
}

#[derive(Debug)]
pub(crate) struct ShapedUplink {
    profile: LinkProfile,
    queue: Arc<Mutex<Queue>>,
    changed: Arc<Notify>,
    delivery: JoinHandle<()>,
}

impl ShapedUplink {
    pub(super) fn new(socket: Arc<UdpSocket>, profile: LinkProfile) -> Self {
        let queue = Arc::new(Mutex::new(Queue {
            next_transmission: Instant::now(),
            next_sequence: 0,
            largest_forwarded_sequence: 0,
            pending: BTreeMap::new(),
            metrics: LinkMetrics::default(),
        }));
        let changed = Arc::new(Notify::new());
        let delivery = tokio::spawn(deliver(socket, queue.clone(), changed.clone()));
        Self {
            profile,
            queue,
            changed,
            delivery,
        }
    }

    pub(super) fn enqueue(&self, destination: SocketAddr, bytes: &[u8]) {
        let profile = self.profile;
        let mut queue = self.queue.lock().unwrap();
        let now = Instant::now();
        queue.next_sequence += 1;
        let sequence = queue.next_sequence;
        let bits_per_second = f64::from(profile.uplink_mbps) * 1_000_000.0;
        let transmission = Duration::from_secs_f64(bytes.len() as f64 * 8.0 / bits_per_second);
        let transmitted_at = queue.next_transmission.max(now) + transmission;
        if transmitted_at - now > Duration::from_millis(profile.queue_ms)
            || queue.pending.len() == MAX_PENDING_DATAGRAMS
        {
            queue.metrics.dropped_by_queue += 1;
            return;
        }
        queue.next_transmission = transmitted_at;
        if profile.drop_every > 0 && sequence.is_multiple_of(profile.drop_every) {
            queue.metrics.dropped_by_profile += 1;
            return;
        }
        let reorder_delay =
            if profile.reorder_every > 0 && sequence.is_multiple_of(profile.reorder_every) {
                profile.reorder_delay_ms
            } else {
                0
            };
        let ready_at = transmitted_at + Duration::from_millis(profile.delay_ms + reorder_delay);
        let key = (ready_at, sequence);
        let wakes_delivery = queue
            .pending
            .first_key_value()
            .is_none_or(|(first, _)| key < *first);
        queue.pending.insert(
            key,
            Datagram {
                destination,
                bytes: bytes.into(),
            },
        );
        drop(queue);
        if wakes_delivery {
            self.changed.notify_one();
        }
    }

    pub(crate) fn metrics(&self) -> LinkMetrics {
        self.queue.lock().unwrap().metrics
    }
}

impl Drop for ShapedUplink {
    fn drop(&mut self) {
        self.delivery.abort();
    }
}

async fn deliver(socket: Arc<UdpSocket>, queue: Arc<Mutex<Queue>>, changed: Arc<Notify>) {
    loop {
        let next = queue
            .lock()
            .unwrap()
            .pending
            .first_key_value()
            .map(|(key, _)| *key);
        let Some((ready_at, _)) = next else {
            changed.notified().await;
            continue;
        };
        if ready_at > Instant::now() {
            tokio::select! {
                _ = changed.notified() => {}
                _ = tokio::time::sleep_until(ready_at) => {}
            }
            continue;
        }
        let Some(((_, sequence), datagram)) = queue.lock().unwrap().pending.pop_first() else {
            continue;
        };
        let sent = socket.send_to(&datagram.bytes, datagram.destination).await;
        let mut queue = queue.lock().unwrap();
        match sent {
            Ok(bytes) if bytes == datagram.bytes.len() => {
                queue.metrics.forwarded_datagrams += 1;
                queue.metrics.forwarded_bytes += bytes as u64;
                if sequence < queue.largest_forwarded_sequence {
                    queue.metrics.reordered_datagrams += 1;
                }
                queue.largest_forwarded_sequence = queue.largest_forwarded_sequence.max(sequence);
            }
            _ => queue.metrics.send_errors += 1,
        }
    }
}
