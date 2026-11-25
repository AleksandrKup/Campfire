use super::{Trace, TraceRoute, active_trace};
use iroh::{Endpoint, endpoint::Connection};
#[cfg(windows)]
use std::path::Path;
use std::{
    io::{self, Write},
    sync::{
        Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

const SAMPLE_PERIOD: Duration = Duration::from_millis(20);
const MAX_SAMPLES: usize = 120_000;
const MAX_ACTIVE_SAMPLERS: usize = 64;

#[derive(Default)]
pub(super) struct TransportTrace {
    samples: Mutex<Vec<Sample>>,
    dropped_samples: AtomicU64,
    rejected_samplers: AtomicU64,
    active_samplers: AtomicUsize,
    next_endpoint: AtomicU64,
}

struct Sample {
    elapsed_us: u128,
    collection_us: u128,
    snapshot: Snapshot,
}

enum Snapshot {
    Connection {
        route: TraceRoute,
        datagrams_sent: u64,
        datagrams_received: u64,
        send_buffer_free: usize,
    },
    Endpoint {
        ordinal: u64,
        relay_bytes_sent: u64,
        relay_bytes_received: u64,
        relay_connected: u64,
        relay_closed: u64,
        relay_failed: u64,
        relay_rate_limited: u64,
    },
}

pub(crate) struct Sampler {
    task: tokio::task::JoinHandle<()>,
    active_samplers: &'static AtomicUsize,
}

impl Drop for Sampler {
    fn drop(&mut self) {
        self.task.abort();
        self.active_samplers.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(crate) fn watch_endpoint(endpoint: Endpoint) -> Option<Sampler> {
    let trace = active_trace()?;
    let transport = trace.transport.as_ref()?;
    let ordinal = transport.next_endpoint.fetch_add(1, Ordering::Relaxed) + 1;
    spawn_sampler(trace, move || {
        let counters = &endpoint.metrics().socket;
        Snapshot::Endpoint {
            ordinal,
            relay_bytes_sent: counters.send_relay.get(),
            relay_bytes_received: counters.recv_data_relay.get(),
            relay_connected: counters.relay_conns_success.get(),
            relay_closed: counters.relay_conns_closed.get(),
            relay_failed: counters.relay_conns_failed.get(),
            relay_rate_limited: counters.relay_conns_ratelimited.get(),
        }
    })
}

pub(crate) fn watch_connection(connection: Connection, route: TraceRoute) -> Option<Sampler> {
    spawn_sampler(active_trace()?, move || {
        let counters = connection.stats();
        Snapshot::Connection {
            route,
            datagrams_sent: counters.frame_tx.datagram,
            datagrams_received: counters.frame_rx.datagram,
            send_buffer_free: connection.datagram_send_buffer_space(),
        }
    })
}

fn spawn_sampler(
    trace: &'static Trace,
    snapshot: impl Fn() -> Snapshot + Send + 'static,
) -> Option<Sampler> {
    let transport = trace.transport.as_ref()?;
    if transport.active_samplers.fetch_add(1, Ordering::Relaxed) >= MAX_ACTIVE_SAMPLERS {
        transport.active_samplers.fetch_sub(1, Ordering::Relaxed);
        transport.rejected_samplers.fetch_add(1, Ordering::Relaxed);
        return None;
    }
    let task = tokio::spawn(async move {
        let mut ticks = tokio::time::interval(SAMPLE_PERIOD);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticks.tick().await;
            if !trace.active.load(Ordering::Relaxed) {
                break;
            }
            let started = Instant::now();
            let snapshot = snapshot();
            transport.record(Sample {
                elapsed_us: started.duration_since(trace.started).as_micros(),
                collection_us: started.elapsed().as_micros(),
                snapshot,
            });
        }
    });
    Some(Sampler {
        task,
        active_samplers: &transport.active_samplers,
    })
}

impl TransportTrace {
    fn record(&self, sample: Sample) {
        if let Ok(mut samples) = self.samples.try_lock()
            && samples.len() < MAX_SAMPLES
        {
            samples.push(sample);
            return;
        }
        self.dropped_samples.fetch_add(1, Ordering::Relaxed);
    }

    #[cfg(windows)]
    pub(super) fn finish(&self, path: &Path) -> io::Result<()> {
        let samples = self
            .samples
            .lock()
            .map_err(|_| io::Error::other("Transport trace lock poisoned"))?;
        let mut output = io::BufWriter::new(std::fs::File::create(path)?);
        write_samples(
            &mut output,
            &samples,
            self.dropped_samples.load(Ordering::Relaxed),
            self.rejected_samplers.load(Ordering::Relaxed),
        )?;
        output.flush()
    }
}

fn write_samples(
    mut writer: impl Write,
    samples: &[Sample],
    dropped_samples: u64,
    rejected_samplers: u64,
) -> io::Result<()> {
    writeln!(
        writer,
        "# dropped_samples={dropped_samples},rejected_samplers={rejected_samplers}"
    )?;
    writeln!(
        writer,
        "elapsed_us,collection_us,kind,ordinal,datagram_tx,datagram_rx,datagram_send_free,relay_send_bytes,relay_receive_bytes,relay_connected,relay_closed,relay_failed,relay_rate_limited"
    )?;
    for sample in samples {
        write!(writer, "{},{},", sample.elapsed_us, sample.collection_us)?;
        match &sample.snapshot {
            Snapshot::Connection {
                route: TraceRoute(ordinal),
                datagrams_sent,
                datagrams_received,
                send_buffer_free,
            } => writeln!(
                writer,
                "connection,{ordinal},{datagrams_sent},{datagrams_received},{send_buffer_free},,,,,,"
            )?,
            Snapshot::Endpoint {
                ordinal,
                relay_bytes_sent,
                relay_bytes_received,
                relay_connected,
                relay_closed,
                relay_failed,
                relay_rate_limited,
            } => writeln!(
                writer,
                "endpoint,{ordinal},,,,{relay_bytes_sent},{relay_bytes_received},{relay_connected},{relay_closed},{relay_failed},{relay_rate_limited}"
            )?,
        }
    }
    Ok(())
}

pub(crate) fn transport_export_preserves_route_ordinals_and_reports_dropped_samples() {
    let transport = TransportTrace::default();
    let connection = || Sample {
        elapsed_us: 12,
        collection_us: 3,
        snapshot: Snapshot::Connection {
            route: TraceRoute(2),
            datagrams_sent: 5,
            datagrams_received: 6,
            send_buffer_free: 7,
        },
    };
    let busy = transport.samples.lock().unwrap();
    transport.record(connection());
    drop(busy);
    transport.record(connection());
    transport.record(Sample {
        elapsed_us: 20,
        collection_us: 1,
        snapshot: Snapshot::Endpoint {
            ordinal: 1,
            relay_bytes_sent: 11,
            relay_bytes_received: 12,
            relay_connected: 1,
            relay_closed: 0,
            relay_failed: 0,
            relay_rate_limited: 1,
        },
    });
    let mut csv = Vec::new();
    write_samples(
        &mut csv,
        &transport.samples.lock().unwrap(),
        transport.dropped_samples.load(Ordering::Relaxed),
        0,
    )
    .unwrap();
    let csv = String::from_utf8(csv).unwrap();
    let rows: Vec<_> = csv.lines().collect();
    assert_eq!(rows[0], "# dropped_samples=1,rejected_samplers=0");
    assert_eq!(rows[2], "12,3,connection,2,5,6,7,,,,,,");
    assert_eq!(rows[3], "20,1,endpoint,1,,,,11,12,1,0,0,1");
    for row in &rows[1..] {
        assert_eq!(row.split(',').count(), 13);
    }
}
