use super::{Output, RoomEvent, Session};
use campfire_application::voice::quality::{Connection, Listener, Reception, Snapshot, Stream};
use campfire_networking::identity::EndpointId;
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) struct Report {
    last_tick: Option<Instant>,
    observed: HashMap<EndpointId, (u64, Instant)>,
    last: Snapshot,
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
        report.last_tick = Some(now);
        let present: HashSet<_> = self
            .members
            .iter()
            .map(|member| member.address.id)
            .collect();
        report.observed.retain(|peer, _| present.contains(peer));
        let reception = |(speaker, playout, rtt_ms)| {
            present.contains(&speaker).then(|| Reception {
                speaker: EndpointId::to_string(&speaker),
                playout,
                rtt_ms,
            })
        };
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
                    pressure,
                });
            }
            let mut receptions: Vec<_> = if local {
                self.sharing
                    .voice_links()
                    .iter()
                    .copied()
                    .filter_map(reception)
                    .collect()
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
                member
                    .presence
                    .voice_samples()
                    .filter_map(reception)
                    .collect()
            };
            if !receptions.is_empty() {
                receptions.sort_unstable_by(|left, right| left.speaker.cmp(&right.speaker));
                next.listeners.push(Listener {
                    peer,
                    reception: receptions,
                });
            }
        }
        if report.last != next {
            report.last = next.clone();
            output.send(RoomEvent::VoiceQuality {
                session: room.session_id,
                snapshot: next,
            });
        }
    }
}
