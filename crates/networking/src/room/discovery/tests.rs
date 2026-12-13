use super::*;
use iroh::SecretKey;

struct Fixture {
    root: PathBuf,
    room: String,
    own: PublicKey,
}
impl Fixture {
    fn new() -> Self {
        let root = crate::storage::initialize()
            .unwrap()
            .settings
            .join("Diagnostics")
            .join(format!(
                "peer-discovery-{}",
                crate::identifiers::random_id()
            ));
        std::fs::create_dir_all(&root).unwrap();
        Self {
            root,
            room: "a".repeat(64),
            own: SecretKey::generate().public(),
        }
    }
    fn directory(&self) -> PeerDirectory {
        PeerDirectory::load(
            &self.root,
            self.room.clone(),
            self.own,
            ReturningRoutes::default(),
        )
        .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let allowed = crate::storage::initialize()
            .unwrap()
            .settings
            .join("Diagnostics")
            .canonicalize()
            .unwrap();
        let root = self.root.canonicalize().unwrap();
        assert!(root != allowed && root.starts_with(&allowed));
        let _ = std::fs::remove_dir_all(root);
    }
}
fn route() -> EndpointAddr {
    EndpointAddr::new(SecretKey::generate().public())
        .with_ip_addr("127.0.0.1:43210".parse().unwrap())
}

pub(crate) fn reverse_dial_waits_for_the_preferred_direction_without_resetting_on_new_rosters() {
    let mut fixture = Fixture::new();
    let mut keys = [fixture.own, SecretKey::generate().public()];
    keys.sort();
    fixture.own = keys[0];
    let mut directory = fixture.directory();
    let other = EndpointAddr::new(keys[1]).with_ip_addr(([127, 0, 0, 1], 43210).into());
    let start = Instant::now();
    directory.observe_roster([other.clone()]);
    let mode = DialRoutes::KnownWithReverseFallback;
    assert!(directory.pending_at(mode, |_| true, 1, start).is_empty());
    directory.observe_roster([other.clone()]);
    assert!(
        directory
            .pending_at(
                mode,
                |_| true,
                1,
                start + REVERSE_DIAL_GRACE - Duration::from_secs(1)
            )
            .is_empty()
    );
    directory.retry_after_admission_change();
    assert_eq!(
        directory.pending_at(mode, |_| true, 1, start + REVERSE_DIAL_GRACE),
        vec![other]
    );

    fixture.own = keys[1];
    let mut directory = fixture.directory();
    let other = EndpointAddr::new(keys[0]).with_ip_addr(([127, 0, 0, 1], 43210).into());
    directory.observe_roster([other.clone()]);
    assert_eq!(directory.pending_at(mode, |_| true, 1, start), vec![other]);
}

pub(crate) fn a_selected_direct_path_fits_even_when_the_advertised_list_is_full() {
    let mut advertised = route();
    for port in 1..32 {
        advertised = advertised.with_ip_addr(([127, 0, 0, 1], port).into());
    }
    let observed = ([127, 0, 0, 1], 43211).into();
    let address = with_observed_direct_path(&advertised, observed);
    assert!(valid_address(&address));
    assert!(address.ip_addrs().any(|socket| *socket == observed));
    assert_eq!(
        address.addrs.intersection(&advertised.addrs).count(),
        MAX_ADDRESS_HINTS - 1
    );
    assert_eq!(with_observed_direct_path(&address, observed), address);

    let oversized = advertised.with_ip_addr(([127, 0, 0, 1], 32).into());
    assert_eq!(
        with_observed_direct_path(&oversized, observed),
        EndpointAddr::new(oversized.id).with_ip_addr(observed)
    );
}

pub(crate) fn a_network_change_retries_confirmed_routes_without_promoting_untrusted_hints_or_writing_data()
 {
    let fixture = Fixture::new();
    let mut directory = fixture.directory();
    let confirmed = route();
    let advertised = route();
    directory.remember_authenticated(confirmed.clone());
    directory.observe_roster([advertised.clone()]);
    directory.flush().unwrap();
    let saved = std::fs::read(&directory.path).unwrap();
    let now = Instant::now();
    for address in [&confirmed, &advertised] {
        directory.attempts.insert(
            address.id,
            Attempt {
                last: now,
                count: 8,
            },
        );
    }
    assert!(
        directory
            .pending_at(DialRoutes::Known, |_| true, 8, now)
            .is_empty()
    );
    directory.retry_after_network_change();
    assert_eq!(
        directory.pending_at(DialRoutes::ConfirmedWithFreshHints, |_| true, 8, now),
        vec![confirmed.clone()]
    );
    assert!(directory.confirmed.contains_key(&confirmed.id));
    assert!(!directory.confirmed.contains_key(&advertised.id));
    assert!(directory.advertised.contains_key(&advertised.id));
    directory.flush().unwrap();
    assert_eq!(std::fs::read(&directory.path).unwrap(), saved);
    // Normal backoff resumes immediately after the first retry.
    assert!(
        directory
            .pending_at(DialRoutes::ConfirmedWithFreshHints, |_| true, 8, now)
            .is_empty()
    );
}

pub(crate) fn contact_routes_refresh_known_keys_without_enrolling_other_friends() {
    let fixture = Fixture::new();
    let approved = route();
    let known = route();
    let unrelated = route();
    let returning = ReturningRoutes {
        members: BTreeSet::from([approved.id]),
        admitted_by_creator: false,
    };
    let mut directory =
        PeerDirectory::load(&fixture.root, fixture.room.clone(), fixture.own, returning).unwrap();
    directory.remember_authenticated(known.clone());
    directory.flush().unwrap();
    let original = std::fs::read(&directory.path).unwrap();
    let fresh = "127.0.0.1:43211".parse().unwrap();
    directory.observe_contacts(&BTreeMap::from([
        (approved.id, Some(fresh)),
        (known.id, Some(fresh)),
        (unrelated.id, Some(fresh)),
        (fixture.own, Some(fresh)),
    ]));
    let start = Instant::now();
    let candidates = directory.pending_at(DialRoutes::ConfirmedWithFreshHints, |_| true, 8, start);
    assert_eq!(candidates.len(), 2);
    // A contact may be the only remaining route. Pruning must not discard
    // either its backoff or the timer for the reverse direction.
    assert!(
        directory
            .pending_at(DialRoutes::Known, |_| true, 8, start)
            .is_empty()
    );
    directory.reverse_dial_waits.insert(approved.id, start);
    directory.trim(super::super::timestamp());
    assert_eq!(directory.reverse_dial_waits.get(&approved.id), Some(&start));
    for peer in [&approved, &known] {
        let address = candidates
            .iter()
            .find(|address| address.id == peer.id)
            .unwrap();
        assert!(address.ip_addrs().any(|socket| *socket == fresh));
        assert!(
            directory
                .connection_route(peer)
                .ip_addrs()
                .any(|socket| *socket == fresh)
        );
    }
    assert_eq!(directory.connection_route(&unrelated), unrelated);
    directory.observe_contacts(&BTreeMap::new());
    directory.trim(super::super::timestamp());
    assert!(!directory.reverse_dial_waits.contains_key(&approved.id));
    assert!(!directory.attempts.contains_key(&approved.id));
    directory.retry_after_network_change();
    assert_eq!(
        directory.pending(DialRoutes::Known, |_| true, 8),
        vec![known]
    );
    directory.flush().unwrap();
    assert_eq!(std::fs::read(&directory.path).unwrap(), original);
}

pub(crate) fn only_authenticated_routes_are_persisted_and_cache_cannot_cross_rooms_or_future_versions()
 {
    let fixture = Fixture::new();
    let mut directory = fixture.directory();
    let advertised = route();
    let confirmed = route();
    directory.observe_roster([advertised.clone()]);
    directory.flush().unwrap();
    assert!(!directory.path.exists());
    directory.remember_authenticated(confirmed.clone());
    directory.flush().unwrap();
    let loaded = fixture.directory();
    assert!(loaded.confirmed.contains_key(&confirmed.id));
    assert!(!loaded.confirmed.contains_key(&advertised.id));
    let newer_hint =
        EndpointAddr::new(confirmed.id).with_ip_addr("127.0.0.1:43211".parse().unwrap());
    directory.observe_roster([newer_hint.clone()]);
    assert_eq!(
        directory.pending(DialRoutes::ConfirmedWithFreshHints, |_| true, 8),
        vec![EndpointAddr::from_parts(
            confirmed.id,
            newer_hint.addrs.into_iter().chain(confirmed.addrs.clone()),
        )]
    );
    assert_eq!(directory.confirmed[&confirmed.id].address, confirmed);
    for (version, room) in [(2, fixture.room.clone()), (1, "b".repeat(64))] {
        let saved = SavedDirectory {
            schema_version: version,
            room_id: room,
            routes: vec![ConfirmedRoute {
                address: confirmed.clone(),
                confirmed_at: super::super::timestamp(),
            }],
        };
        let bytes = serde_json::to_vec(&saved).unwrap();
        std::fs::write(&directory.path, &bytes).unwrap();
        let mut invalid = fixture.directory();
        assert!(invalid.confirmed.is_empty());
        assert!(invalid.notice().is_some());
        invalid.remember_authenticated(route());
        invalid.flush().unwrap();
        assert_eq!(std::fs::read(&directory.path).unwrap(), bytes);
    }
}

pub(crate) fn retries_use_backoff_and_give_untried_candidates_a_turn_without_dialing_self() {
    let fixture = Fixture::new();
    let mut directory = fixture.directory();
    let candidates: Vec<_> = (0..12).map(|_| route()).collect();
    directory.observe_roster(candidates.clone());
    directory.observe_roster([
        EndpointAddr::new(fixture.own).with_ip_addr("127.0.0.1:12345".parse().unwrap())
    ]);
    let start = Instant::now();
    let first = directory.pending_at(DialRoutes::Known, |_| true, 8, start);
    let second = directory.pending_at(DialRoutes::Known, |_| true, 8, start);
    assert_eq!(first.len(), 8);
    assert_eq!(second.len(), 4);
    assert!(
        !second
            .iter()
            .any(|route| first.iter().any(|previous| previous.id == route.id))
    );
    assert!(
        directory
            .pending_at(
                DialRoutes::Known,
                |_| true,
                8,
                start + Duration::from_secs(3)
            )
            .is_empty()
    );
    assert_eq!(
        directory
            .pending_at(
                DialRoutes::Known,
                |_| true,
                12,
                start + Duration::from_secs(4)
            )
            .len(),
        12
    );
    assert!(
        directory
            .pending_at(
                DialRoutes::Known,
                |_| true,
                8,
                start + Duration::from_secs(11)
            )
            .is_empty()
    );
    assert_eq!(
        directory
            .pending_at(
                DialRoutes::Known,
                |key| *key == candidates[0].id,
                8,
                start + Duration::from_secs(12)
            )
            .len(),
        1
    );
    directory.remember_authenticated(candidates[0].clone());
    assert_eq!(
        directory
            .pending_at(
                DialRoutes::Known,
                |key| *key == candidates[0].id,
                8,
                start + Duration::from_secs(12)
            )
            .len(),
        1
    );
}

pub(crate) fn fresh_roster_routes_shorten_backoff_without_retrying_an_unchanged_address() {
    let fixture = Fixture::new();
    let mut directory = fixture.directory();
    let original = route();
    directory.observe_roster([original.clone()]);
    let start = Instant::now();
    let dial = |directory: &mut PeerDirectory, seconds| {
        directory.pending_at(
            DialRoutes::Known,
            |_| true,
            1,
            start + Duration::from_secs(seconds),
        )
    };
    for seconds in [0, 4, 12] {
        assert_eq!(
            dial(&mut directory, seconds),
            std::slice::from_ref(&original)
        );
    }
    directory.observe_roster([original.clone()]);
    assert!(dial(&mut directory, 16).is_empty());

    let refreshed = EndpointAddr::new(original.id).with_ip_addr("127.0.0.1:53241".parse().unwrap());
    directory.observe_roster([refreshed.clone()]);
    assert!(dial(&mut directory, 15).is_empty());
    assert_eq!(dial(&mut directory, 16), [refreshed]);
}

pub(crate) fn fresh_roster_routes_take_precedence_in_a_full_saved_address_list() {
    let fixture = Fixture::new();
    let mut directory = fixture.directory();
    let mut confirmed = route();
    for port in 43000..43031 {
        confirmed = confirmed.with_ip_addr(([127, 0, 0, 1], port).into());
    }
    directory.remember_authenticated(confirmed.clone());
    directory.flush().unwrap();
    let mut directory = fixture.directory();
    assert!(directory.notice().is_none());
    assert_eq!(directory.confirmed[&confirmed.id].address, confirmed);
    let fresh_socket = "127.0.0.1:53241".parse().unwrap();
    directory.observe_roster([EndpointAddr::new(confirmed.id).with_ip_addr(fresh_socket)]);

    let now = Instant::now();
    let candidate = directory
        .pending_at(DialRoutes::Known, |_| true, 1, now)
        .pop()
        .unwrap();
    assert_eq!(candidate.addrs.len(), MAX_ADDRESS_HINTS);
    assert!(candidate.ip_addrs().any(|socket| *socket == fresh_socket));
    let saved_candidate = directory
        .pending_at(
            DialRoutes::ConfirmedWithFreshHints,
            |_| true,
            1,
            now + Duration::from_secs(4),
        )
        .pop()
        .unwrap();
    assert_eq!(saved_candidate.id, confirmed.id);
    assert_eq!(saved_candidate.addrs.len(), MAX_ADDRESS_HINTS);
    assert!(
        saved_candidate
            .ip_addrs()
            .any(|socket| *socket == fresh_socket)
    );
    let invitation_socket = "127.0.0.1:53242".parse().unwrap();
    let creator_route = directory
        .connection_route(&EndpointAddr::new(confirmed.id).with_ip_addr(invitation_socket));
    assert_eq!(creator_route.addrs.len(), MAX_ADDRESS_HINTS);
    assert!(
        creator_route
            .ip_addrs()
            .any(|socket| *socket == fresh_socket)
    );
    assert!(
        creator_route
            .ip_addrs()
            .any(|socket| *socket == invitation_socket)
    );
}

pub(crate) fn discovery_roster_fits_the_control_frame_with_fifty_active_voice_listeners() {
    use crate::room::{Member, Presence, VoiceLinkSample, protocol::RoomMessage};
    let addresses: Vec<_> = (0..50).map(|_| route()).collect();
    let members: Vec<_> = addresses
        .iter()
        .map(|address| Member {
            address: address.clone(),
            name: "Active listener".into(),
            structured_calls: true,
            presence: Presence {
                voice: true,
                media_sample_id: Some(1),
                voice_link_samples: addresses
                    .iter()
                    .filter(|speaker| speaker.id != address.id)
                    .map(|speaker| VoiceLinkSample {
                        speaker: speaker.id,
                        playout: Default::default(),
                        rtt_ms: Some(10),
                    })
                    .collect(),
                ..Presence::default()
            },
            contact: None,
        })
        .collect();
    let encode = |roster| serde_json::to_vec(&RoomMessage::Roster(roster)).unwrap();
    assert!(encode(members.clone()).len() > super::super::MAX_CONTROL_PACKET_BYTES);
    let compact = super::super::connections::discovery_roster(&members);
    assert!(encode(compact.clone()).len() < super::super::MAX_CONTROL_PACKET_BYTES);
    assert!(compact.iter().map(|member| &member.address).eq(&addresses));
    assert!(
        compact
            .iter()
            .all(|member| member.presence.voice_link_samples.is_empty())
    );
}

pub(crate) fn stale_and_oversized_caches_are_bounded_and_do_not_replace_future_data() {
    let fixture = Fixture::new();
    let mut directory = fixture.directory();
    let now = super::super::timestamp();
    directory.remember_at(route(), now - CACHE_LIFETIME_SECONDS);
    directory.trim(now);
    assert!(directory.confirmed.is_empty());
    directory.remember_at(route(), now);
    directory.flush().unwrap();
    let oversized = vec![b'x'; MAX_CACHE_BYTES as usize + 1];
    std::fs::write(&directory.path, &oversized).unwrap();
    let mut loaded = fixture.directory();
    assert!(loaded.notice().is_some());
    assert!(loaded.confirmed.is_empty());
    loaded.remember_authenticated(route());
    loaded.flush().unwrap();
    assert_eq!(std::fs::read(&directory.path).unwrap(), oversized);
}

pub(crate) fn large_confirmed_route_sets_are_saved_within_the_readable_file_budget() {
    let fixture = Fixture::new();
    let mut directory = fixture.directory();
    for _ in 0..MAX_CACHED_ROUTES {
        let mut address = EndpointAddr::new(SecretKey::generate().public());
        for suffix in 0x1000..0x1020 {
            let socket = format!("[2001:db8:abcd:1234:4321:5678:fedc:{suffix:x}]:65535")
                .parse()
                .unwrap();
            address = address.with_ip_addr(socket);
        }
        directory.remember_authenticated(address);
    }
    assert_eq!(directory.confirmed.len(), MAX_CACHED_ROUTES);
    directory.flush().unwrap();
    assert!(std::fs::metadata(&directory.path).unwrap().len() <= MAX_CACHE_BYTES);
    let loaded = fixture.directory();
    assert!(loaded.notice().is_none());
    assert!(!loaded.confirmed.is_empty());
    assert!(loaded.confirmed.len() < MAX_CACHED_ROUTES);
}
