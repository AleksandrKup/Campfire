use super::admission_tests::{approve, members, ready};
use super::tests::event_matching;
use super::{Command, Event, Invite, RoomHandle};
use crate::networking::mode::NetworkMode;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

struct Fixture {
    root: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        Self {
            root: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join(format!("room-recovery-{}", super::random_id())),
        }
    }
    fn settings(&self, name: &str) -> PathBuf {
        let path = self.root.join(name).join("DataCampfire/Settings");
        std::fs::create_dir_all(&path).unwrap();
        path
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        assert!(
            self.root
                .starts_with(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target"))
        );
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
fn connect(path: &Path, name: &str, invitation: Option<Invite>) -> RoomHandle {
    super::start(
        path.to_path_buf(),
        name.into(),
        invitation,
        NetworkMode::LocalNetwork,
    )
}
fn stop(handle: RoomHandle) {
    handle.stop_and_wait().unwrap();
    drop(handle);
}
fn message(sender: &RoomHandle, receiver: &RoomHandle, text: &str) {
    sender
        .commands
        .blocking_send(Command::Text {
            text: text.into(),
            media: None,
            reply_to: None,
        })
        .unwrap();
    event_matching(
        receiver,
        |event| matches!(event, Event::Message(message) if message.text == text),
    );
}

#[test]
fn admitted_peers_recover_after_individual_and_simultaneous_restarts_without_the_creator() {
    let fixture = Fixture::new();
    let host_path = fixture.settings("host");
    let first_path = fixture.settings("first");
    let second_path = fixture.settings("second");
    let mut identities = [iroh::SecretKey::generate(), iroh::SecretKey::generate()];
    identities.sort_by_key(|identity| identity.public().to_string());
    // The lower key must initiate recovery too; ordinary mesh tie-breaking
    // alone cannot recover a restarted lower-key member at its saved address.
    std::fs::write(first_path.join("identity.key"), identities[0].to_bytes()).unwrap();
    std::fs::write(second_path.join("identity.key"), identities[1].to_bytes()).unwrap();
    let host = connect(&host_path, "Host", None);
    let (invite, _) = ready(&host);
    let first = connect(&first_path, "First", Some(invite.clone()));
    let (_, first_id) = ready(&first);
    approve(&host, &first_id);
    members(&first, 2);
    let second = connect(&second_path, "Second", Some(invite.clone()));
    let (_, second_id) = ready(&second);
    approve(&host, &second_id);
    for handle in [&host, &first, &second] {
        members(handle, 3);
    }
    stop(host);
    for handle in [&first, &second] {
        members(handle, 2);
    }
    stop(first);
    members(&second, 1);
    let first = connect(&first_path, "First restarted", Some(invite.clone()));
    assert_eq!(ready(&first).1, first_id);
    for handle in [&first, &second] {
        members(handle, 2);
    }
    message(&first, &second, "После возврата младшего ключа");
    message(&second, &first, "Ответ без создателя");
    stop(first);
    stop(second);
    // Both saved keys and ports return while the creator remains stopped.
    let first = connect(&first_path, "First cold", Some(invite.clone()));
    let second = connect(&second_path, "Second cold", Some(invite.clone()));
    assert_eq!(ready(&first).1, first_id);
    assert_eq!(ready(&second).1, second_id);
    for handle in [&first, &second] {
        members(handle, 2);
    }
    message(&first, &second, "Оба перезапущены");
    let packet = crate::media::voice_codec::VoiceEncoder::new()
        .unwrap()
        .encode(
            crate::media::voice_codec::VoiceHeader {
                session: 500,
                sequence: 0,
            },
            &[0; crate::media::voice_codec::FRAME_SAMPLES],
        )
        .unwrap();
    first.audio.blocking_send(packet.clone()).unwrap();
    let (author, received) = second
        .audio_events
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    assert_eq!(author, first_id);
    assert_eq!(received, packet);
    // In-app room switching drops the old handle without waiting for its
    // QUIC shutdown. The saved port must be reused after that short release.
    drop(first);
    let first = connect(
        &first_path,
        "First immediate replacement",
        Some(invite.clone()),
    );
    assert_eq!(ready(&first).1, first_id);
    for handle in [&first, &second] {
        members(handle, 2);
    }
    message(&first, &second, "После немедленной замены RoomHandle");
    let stranger_path = fixture.settings("stranger");
    std::fs::create_dir_all(stranger_path.join("RoomAdmission")).unwrap();
    let permit_name = format!("{}.permit.json", invite.room_id());
    std::fs::copy(
        first_path.join("RoomAdmission").join(&permit_name),
        stranger_path.join("RoomAdmission").join(&permit_name),
    )
    .unwrap();
    let cache_name = format!("{}.json", invite.room_id());
    std::fs::create_dir_all(stranger_path.join("RoomPeers")).unwrap();
    std::fs::copy(
        first_path.join("RoomPeers").join(&cache_name),
        stranger_path.join("RoomPeers").join(&cache_name),
    )
    .unwrap();
    let stranger = connect(
        &stranger_path,
        "Stranger with copied addresses",
        Some(invite),
    );
    ready(&stranger);
    let deadline = std::time::Instant::now() + Duration::from_millis(500);
    while std::time::Instant::now() < deadline {
        while let Ok(event) = stranger.events.try_recv() {
            if let Event::Members(members) = event {
                assert_eq!(members.len(), 1);
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    stop(stranger);
    stop(first);
    stop(second);
}
