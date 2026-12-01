use super::{Output, RoomEvent, Session};
use campfire_application::{
    media_statistics::{SendPressureSample, VoicePlayoutStatistics},
    voice::quality::{Connection, Listener, Reception, Snapshot, Stream},
};
use campfire_networking::identity::EndpointId;
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) struct Report {
    last_tick: Option<Instant>,
    observed: HashMap<EndpointId, (u64, Instant)>,
    voice: HashMap<(EndpointId, EndpointId), VoiceSample>,
    pressure: HashMap<EndpointId, SendPressureSample>,
    last: Snapshot,
}

struct VoiceSample {
    observed_at: Instant,
    last_used: Instant,
    raw: VoicePlayoutStatistics,
    interval: VoicePlayoutStatistics,
}

impl Session {
    pub(super) fn publish_quality(&mut self, output: &Output<RoomEvent>) {
        let Some(room) = &self.room else {
            return;
        };
        let now = Instant::now();
        let report = &mut self.quality;
        if report
            .last_tick
            .is_some_and(|last| now.duration_since(last) < Duration::from_secs(1))
        {
            return;
        }
        let previous_tick = report.last_tick.replace(now).unwrap_or(now);
        let mut previous_pressure = std::mem::take(&mut report.pressure);
        let present: HashSet<_> = self
            .members
            .iter()
            .map(|member| member.address.id)
            .collect();
        report.observed.retain(|peer, _| present.contains(peer));
        let mut next = Snapshot::default();
        for member in &self.members {
            let id = member.address.id;
            let peer = id.to_string();
            let local = peer == self.own_id;
            let sharing = if local {
                self.sharing.outgoing_quality()
            } else {
                member.presence.sharing.then(|| {
                    (
                        member.presence.source_rates(),
                        member.presence.stream_pressure(),
                    )
                })
            };
            if let Some((source, pressure)) = sharing {
                next.streams.push(Stream {
                    peer: peer.clone(),
                    local,
                    source,
                    pressure: pressure.map(|current| {
                        report.pressure.insert(id, current);
                        let previous = previous_pressure
                            .remove(&id)
                            .filter(|_| now.duration_since(previous_tick) < Duration::from_secs(4))
                            .unwrap_or(current);
                        current.since(previous)
                    }),
                });
            }
            let (observed_at, samples) = if local {
                (now, self.sharing.voice_links().to_vec())
            } else {
                let network = self
                    .sharing
                    .connections()
                    .get(&peer)
                    .map_or_else(Default::default, |status| status.viewer_connection(now));
                next.connections.push(Connection {
                    peer: peer.clone(),
                    network,
                });
                let Some(serial) = member.presence.voice_report_serial() else {
                    report.observed.remove(&id);
                    continue;
                };
                let observed = report.observed.entry(id).or_insert((serial, now));
                if observed.0 != serial {
                    *observed = (serial, now);
                }
                if now.duration_since(observed.1) >= Duration::from_secs(4) {
                    continue;
                }
                (observed.1, member.presence.voice_samples().collect())
            };
            let mut receptions = Vec::new();
            for (speaker, raw, rtt_ms) in samples {
                if !present.contains(&speaker) {
                    continue;
                }
                let sample = report.voice.entry((id, speaker)).or_insert(VoiceSample {
                    observed_at,
                    last_used: now,
                    raw,
                    interval: raw.since(raw),
                });
                if sample.observed_at != observed_at {
                    let previous = if observed_at.duration_since(sample.observed_at)
                        < Duration::from_secs(4)
                    {
                        sample.raw
                    } else {
                        raw
                    };
                    sample.observed_at = observed_at;
                    sample.raw = raw;
                    sample.interval = raw.since(previous);
                }
                sample.last_used = now;
                receptions.push(Reception {
                    speaker: speaker.to_string(),
                    playout: sample.interval,
                    rtt_ms,
                });
            }
            if !receptions.is_empty() {
                receptions.sort_unstable_by(|left, right| left.speaker.cmp(&right.speaker));
                next.listeners.push(Listener {
                    peer,
                    reception: receptions,
                });
            }
        }
        report.voice.retain(|_, sample| sample.last_used == now);
        if report.last != next {
            report.last = next.clone();
            output.send(RoomEvent::VoiceQuality {
                session: room.session_id,
                snapshot: next,
            });
        }
    }
}
