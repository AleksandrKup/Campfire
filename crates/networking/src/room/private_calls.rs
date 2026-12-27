use super::Invite;
use anyhow::{Result, ensure};
use campfire_application::room::admission::AdmissionFailure;
use iroh::{EndpointAddr, PublicKey, SecretKey};
use std::collections::BTreeSet;

impl Invite {
    pub fn is_private_call(&self) -> bool {
        self.private_call_members.is_some()
    }

    pub(super) fn create_private_call(
        host: EndpointAddr,
        secret: String,
        identity: &SecretKey,
        mut members: BTreeSet<PublicKey>,
    ) -> Result<Self> {
        members.insert(identity.public());
        let mut invite = Self::create(host, secret, identity)?;
        invite.private_call_members = Some(members);
        invite.renew(identity, super::InvitationLifetime::OneHour)?;
        Ok(invite)
    }
    pub(super) fn validate_private_call_members(&self) -> Result<(), AdmissionFailure> {
        if let Some(members) = &self.private_call_members
            && (self
                .validity
                .expires_at
                .saturating_sub(self.validity.issued_at)
                > 3600
                || members.len() < 2
                || !members.contains(&self.host.id))
        {
            return Err(AdmissionFailure::InvitationInvalid);
        }
        Ok(())
    }
    pub(super) fn ensure_private_call_member(&self, member: PublicKey) -> Result<()> {
        ensure!(
            self.private_call_members
                .as_ref()
                .is_none_or(|members| members.contains(&member)),
            AdmissionFailure::PrivateCallNotInvited
        );
        Ok(())
    }
}

#[cfg(feature = "test-support")]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn private_call_members_are_signed_and_do_not_change_shared_room_identifiers() {
        let host = SecretKey::generate();
        let guest = SecretKey::generate().public();
        let outsider = SecretKey::generate().public();
        let shared = Invite::create(host.public().into(), "x".repeat(43), &host).unwrap();
        let private = Invite::create_private_call(
            host.public().into(),
            "x".repeat(43),
            &host,
            BTreeSet::from([guest]),
        )
        .unwrap();
        assert_ne!(private.room_id(), shared.room_id());
        assert!(private.ensure_private_call_member(guest).is_ok());
        assert!(private.ensure_private_call_member(outsider).is_err());
        let mut edited = private.clone();
        edited.private_call_members = None;
        assert!(edited.validate().is_err());
        edited = private.clone();
        edited
            .private_call_members
            .as_mut()
            .unwrap()
            .insert(outsider);
        assert!(edited.validate().is_err());
        let restored = Invite::parse(&private.encode().unwrap()).unwrap();
        assert_eq!(restored.private_call_members, private.private_call_members);
        let mut overlong = private.clone();
        assert!(
            overlong
                .renew(&host, super::super::InvitationLifetime::SevenDays)
                .is_err()
        );
        let restored = Invite::parse(&shared.encode().unwrap()).unwrap();
        assert_eq!(restored.room_id(), shared.room_id());
        assert!(restored.private_call_members.is_none());
    }

    pub(crate) fn real_quic_private_call_admits_invited_keys_and_rejects_an_outsider_at_both_neighbors()
     {
        use crate::room::{self, Command, Event, Member, Presence, RoomMessage};
        use room::tests::event_matching;
        use std::time::Duration;
        let root = crate::storage::initialize()
            .unwrap()
            .settings
            .join("Diagnostics")
            .join(format!("private-quic-{}", crate::identifiers::random_id()));
        let guest_key = SecretKey::generate();
        for directory in ["host", "guest"] {
            std::fs::create_dir_all(root.join(directory)).unwrap();
        }
        std::fs::write(root.join("guest/identity.key"), guest_key.to_bytes()).unwrap();
        let host = room::start_private_call(
            root.join("host"),
            "Host".into(),
            BTreeSet::from([guest_key.public()]),
            true,
        );
        let (invite, _) = room::admission_tests::ready(&host);
        let guest = room::start(
            root.join("guest"),
            "Guest".into(),
            Some(invite.clone()),
            true,
        );
        room::admission_tests::ready(&guest);
        let Event::Members(members) = event_matching(
            &host,
            |event| matches!(event, Event::Members(members) if members.len() == 2),
        ) else {
            unreachable!()
        };
        let guest_address = members
            .iter()
            .find(|member| member.address.id == guest_key.public())
            .unwrap()
            .address
            .clone();
        room::admission_tests::members(&guest, 2);
        room::tests::join_fixture_voice(&[&host, &guest]);
        let packet = campfire_audio::voice_codec::VoiceEncoder::new()
            .unwrap()
            .encode(
                campfire_audio::voice_codec::VoiceHeader {
                    session: 77,
                    sequence: 0,
                },
                &[0; campfire_audio::voice_codec::FRAME_SAMPLES],
            )
            .unwrap();
        guest.audio.blocking_send(packet.clone()).unwrap();
        assert_eq!(
            host.audio_events
                .recv_timeout(Duration::from_secs(3))
                .unwrap()
                .1,
            packet
        );
        guest
            .commands
            .blocking_send(Command::Text {
                id: crate::identifiers::random_id(),
                channel: Default::default(),
                text: "Private message".into(),
                media: None,
                reply_to: None,
            })
            .unwrap();
        event_matching(
            &host,
            |event| matches!(event, Event::Message(message) if message.text == "Private message"),
        );
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let outsider = room::loopback_endpoint_builder()
                .unwrap()
                .bind()
                .await
                .unwrap();
            for address in [invite.host.clone(), guest_address] {
                let connection = outsider.connect(address, room::ALPN).await.unwrap();
                let (mut send_stream, mut receive_stream) = connection.open_bi().await.unwrap();
                room::protocol::write_wire(
                    &mut send_stream,
                    &RoomMessage::SecureHello {
                        chat_stream: false,
                        admission_delegations: Vec::new(),
                        access_decisions: Vec::new(),
                        invitation: Box::new(invite.clone()),
                        member: Box::new(Member {
                            structured_calls: true,
                            name: "Guest".into(),
                            address: outsider.addr(),
                            presence: Presence::default(),
                            contact: None,
                        }),
                        permit: None,
                        grant: None,
                    },
                )
                .await
                .unwrap();
                assert!(matches!(
                    tokio::time::timeout(
                        Duration::from_secs(3),
                        room::protocol::read_wire(&mut receive_stream)
                    )
                    .await
                    .unwrap(),
                    Ok(RoomMessage::AdmissionRejected { .. })
                ));
                connection.close(0u32.into(), b"done");
            }
            outsider.close().await;
        });
        for handle in [&host, &guest] {
            while let Ok(event) = handle.events.try_recv() {
                assert!(!matches!(event, Event::AdmissionRequested { .. }));
            }
        }
        assert!(
            !root
                .join("host/RoomAdmission")
                .join(format!("{}.approved.json", invite.room_id()))
                .exists()
        );
        assert!(
            !root
                .join("guest/RoomAdmission")
                .join(format!("{}.permit.json", invite.room_id()))
                .exists()
        );
        host.stop_and_wait().unwrap();
        guest.stop_and_wait().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }
}
