use super::{Fixture, members, message, ready, stop};
use crate::mode::EndpointMode;
use crate::room::{
    self, Event, Invite, Member, Presence, RoomMessage,
    admission::Permit,
    protocol::{read_wire, write_wire},
};
use anyhow::{Context, Result, ensure};
use campfire_application::room::{admission::AdmissionFailure, notice::Notice};
use iroh::{Endpoint, SecretKey};
use std::time::Duration;

fn participant(endpoint: &Endpoint) -> Member {
    Member {
        structured_calls: true,
        name: "Peer".into(),
        address: endpoint.addr(),
        presence: Presence::default(),
        contact: None,
    }
}

fn hello(endpoint: &Endpoint, invite: &Invite, grant: Option<Permit>) -> RoomMessage {
    RoomMessage::SecureHello {
        chat_stream: false,
        admission_delegations: vec![],
        access_decisions: vec![],
        invitation: Box::new(invite.clone()),
        member: Box::new(participant(endpoint)),
        permit: None,
        grant: grant.map(Box::new),
    }
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?)
}

pub(crate) fn rejected_renewals_do_not_announce_a_guest_or_interrupt_other_voice_links()
-> Result<()> {
    let fixture = Fixture::new();
    let runtime = runtime()?;
    let owner = SecretKey::generate();
    let host_path = fixture.settings("creator");
    std::fs::write(host_path.join("identity.key"), owner.to_bytes())?;
    let mut invitation = Invite::create(owner.public().into(), "c".repeat(43), &owner)?;
    invitation.enable_automatic_admission(&owner, room::InvitationLifetime::OneDay)?;
    let host = room::start(
        host_path,
        "Host".into(),
        Some(invitation),
        EndpointMode::Loopback,
    );
    let (invitation, _) = ready(&host);
    let friend = room::start(
        fixture.settings("friend"),
        "Friend".into(),
        Some(invitation.clone()),
        EndpointMode::Loopback,
    );
    ready(&friend);
    members(&host, 2);
    members(&friend, 2);
    room::tests::join_fixture_voice(&[&host, &friend]);

    // Reproduce a client rejecting its grant after the creator has sent the
    // hello and bootstrap, before the client commits to this particular link.
    let key = SecretKey::generate();
    let guest = runtime.block_on(
        room::loopback_endpoint_builder()?
            .secret_key(key.clone())
            .bind(),
    )?;
    for _ in 0..3 {
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(5), async {
                let connection = guest.connect(invitation.host.clone(), room::ALPN).await?;
                let (mut sending, mut receiving) = connection.open_bi().await?;
                write_wire(&mut sending, &hello(&guest, &invitation, None)).await?;
                ensure!(matches!(
                    read_wire(&mut receiving).await?,
                    RoomMessage::SecureHello { grant: Some(_), .. }
                ));
                ensure!(matches!(
                    read_wire(&mut receiving).await?,
                    RoomMessage::Roster(_)
                ));
                connection.close(1u32.into(), b"room admission rejected");
                Ok::<_, anyhow::Error>(())
            })
            .await?
        })?;
        // A snapshot is queued by the actor after processing the bootstrap.
        super::fixture_snapshot(&host, Duration::from_secs(2)).map_err(anyhow::Error::msg)?;
        for handle in [&host, &friend] {
            for event in handle.events.try_iter() {
                if let Event::Members(list) = event {
                    ensure!(
                        list.len() == 2,
                        "Unconfirmed guest was announced to the room"
                    );
                    ensure!(list.iter().all(|member| member.presence.voice));
                }
            }
        }
    }
    runtime.block_on(guest.close());
    message(&host, &friend, "The existing link survived");
    let guest_path = fixture.settings("guest");
    std::fs::write(guest_path.join("identity.key"), key.to_bytes())?;
    let guest = room::start(
        guest_path,
        "Guest".into(),
        Some(invitation),
        EndpointMode::Loopback,
    );
    ensure!(ready(&guest).1 == key.public().to_string());
    for handle in [&host, &friend, &guest] {
        members(handle, 3);
    }
    guest
        .audio
        .select_channel(Some(crate::voice_channels::VoiceChannel::General));
    for handle in [&host, &friend, &guest] {
        room::tests::event_matching(handle, |event| {
            matches!(event,
            Event::Members(list) if list.len() == 3 && list.iter().all(|member| member.presence.voice))
        });
    }
    message(&guest, &friend, "Guest to friend");
    message(&friend, &guest, "Friend to guest");
    message(&guest, &host, "Guest to host");
    message(&host, &guest, "Host to guest");
    stop(guest);
    stop(friend);
    stop(host);
    Ok(())
}

pub(crate) fn returning_guest_keeps_valid_membership_when_the_creator_clock_is_ahead() -> Result<()>
{
    check_clock_recovery(true)
}

pub(crate) fn first_join_waits_for_a_valid_grant_then_retries_without_restart() -> Result<()> {
    check_clock_recovery(false)
}

fn check_clock_recovery(returning: bool) -> Result<()> {
    let fixture = Fixture::new();
    let runtime = runtime()?;
    let owner = SecretKey::generate();
    let host = runtime.block_on(
        room::loopback_endpoint_builder()?
            .secret_key(owner.clone())
            .alpns(vec![room::ALPN.to_vec()])
            .bind(),
    )?;
    let invite = Invite::create(host.addr(), "s".repeat(43), &owner)?;
    let key = SecretKey::generate();
    let path = fixture.settings("guest");
    std::fs::write(path.join("identity.key"), key.to_bytes())?;
    let permit_path = path
        .join("RoomAdmission")
        .join(format!("{}.permit.json", invite.room_id()));
    std::fs::create_dir_all(permit_path.parent().unwrap())?;
    let previous_bytes = if returning {
        let previous = Permit::issue_at(&invite, &owner, key.public(), room::timestamp() - 86_400);
        crate::storage::save_json(&permit_path, &previous)?;
        Some(std::fs::read(&permit_path)?)
    } else {
        None
    };
    let guest = room::start(
        path,
        "Guest".into(),
        Some(invite.clone()),
        EndpointMode::Loopback,
    );
    ready(&guest);
    let exchange = |clock_ahead: bool| {
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(18), async {
                let connection = host
                    .accept()
                    .await
                    .context("Missing incoming connection")?
                    .await?;
                let (mut sending, mut receiving) = connection.accept_bi().await?;
                ensure!(matches!(
                    read_wire(&mut receiving).await?,
                    RoomMessage::SecureHello { permit, .. } if permit.is_some() == returning
                ));
                // Version 0.2.21 sends a replacement even for an admitted guest.
                let issued = room::timestamp() + if clock_ahead { 600 } else { 0 };
                let grant = Permit::issue_at(&invite, &owner, key.public(), issued);
                write_wire(&mut sending, &hello(&host, &invite, Some(grant))).await?;
                if clock_ahead && !returning {
                    ensure!(read_wire(&mut receiving).await.is_err());
                    return Ok(None);
                }
                write_wire(&mut sending, &RoomMessage::Roster(vec![participant(&host)])).await?;
                ensure!(matches!(
                    read_wire(&mut receiving).await?,
                    RoomMessage::Roster(_)
                ));
                Ok::<_, anyhow::Error>(Some((connection, sending, receiving)))
            })
            .await?
        })
    };
    let link = if returning {
        exchange(true).context("A redundant grant disconnected an admitted guest")?
    } else {
        ensure!(exchange(true)?.is_none());
        room::tests::event_matching(&guest, |event| {
            if let Event::Members(list) = event {
                assert_eq!(list.len(), 1);
            }
            matches!(
                event,
                Event::Status(Notice::Admission(AdmissionFailure::PermitFromFuture))
            )
        });
        ensure!(!permit_path.exists());
        exchange(false).context("Guest did not retry after the clock was corrected")?
    };
    ensure!(link.is_some());
    members(&guest, 2);
    let saved = std::fs::read(permit_path)?;
    if let Some(previous) = previous_bytes {
        ensure!(saved == previous);
    }
    serde_json::from_slice::<Permit>(&saved)?.verify(&invite, key.public())?;
    stop(guest);
    drop(link);
    runtime.block_on(host.close());
    Ok(())
}
