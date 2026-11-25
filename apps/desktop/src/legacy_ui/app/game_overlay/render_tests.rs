use super::*;
use crate::{
    app::profile_avatar::AvatarCache,
    media::voice_codec::{FRAME_SAMPLES, VoiceEncoder, VoiceHeader},
    networking::room::{self, Command, Event, Member, Presence, RoomHandle},
    profile_avatar::ProfileAvatar,
    voice_channels::VoiceChannel,
};

fn wait_for(room: &RoomHandle, matches: impl Fn(&Event) -> bool) -> Event {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let event = room
            .events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("Expected room event");
        if matches(&event) {
            return event;
        }
    }
}

fn guest_members(host: &RoomHandle, guest: &str, speaking: bool) -> Vec<Member> {
    let Event::Members(members) = wait_for(host, |event| {
        matches!(event, Event::Members(members) if members.len() == 2
            && members.iter().all(|member| member.presence.is_in_voice_channel(VoiceChannel::General))
            && members.iter().any(|member| {
            member.address.id.to_string() == guest
                && member.presence.avatar_digest.is_some()
                && member.presence.speaking == speaking
        }))
    }) else {
        unreachable!()
    };
    members
}

fn paint(context: &egui::Context, avatars: &AvatarCache, members: &[Member]) -> egui::FullOutput {
    let view = ViewState {
        snapshot: Snapshot {
            room: "Проверка звука".into(),
            participants: game_overlay::participants(members),
            ..Default::default()
        },
        ..Default::default()
    };
    let mut output = context.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(284.0, 450.0),
            )),
            ..Default::default()
        },
        |interface| {
            draw_cached_overlay(interface, &view, avatars);
        },
    );
    output.textures_delta.clear();
    output
}

fn speaking_rings(output: &egui::FullOutput) -> usize {
    output
        .shapes
        .iter()
        .filter(|shape| {
            matches!(&shape.shape, egui::Shape::Circle(circle)
            if circle.stroke.color == crate::ui::theme::success_color())
        })
        .count()
}

#[test]
fn room_voice_activity_draws_a_green_ring_around_the_cached_avatar() {
    let root = crate::storage::test_fixture_root()
        .join(format!("overlay-{}", crate::identifiers::random_id()));
    let host_settings = root.join("host/DataCampfire/Settings");
    let guest_settings = root.join("guest/DataCampfire/Settings");
    for settings in [&host_settings, &guest_settings] {
        std::fs::create_dir_all(settings).unwrap();
    }
    let host =
        room::start_automatically_approved_fixture(host_settings, "Ведущий".into(), None, true);
    let Event::Ready { invite, .. } = wait_for(&host, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    let guest = room::start(guest_settings, "Гость".into(), Some(invite), true);
    let Event::Ready {
        own_id: guest_id, ..
    } = wait_for(&guest, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    for room in [&host, &guest] {
        room.audio.select_channel(Some(VoiceChannel::General));
    }
    let avatar = ProfileAvatar::solid_for_test([40, 80, 120, 255]);
    let digest = avatar.digest();
    guest
        .commands
        .blocking_send(Command::SetAvatar(Some(avatar)))
        .unwrap();
    let silent_members = guest_members(&host, &guest_id, false);
    let mut chat_cache = AvatarCache::default();
    let overlay_cache = chat_cache.clone();
    chat_cache.observe(&guest_id, Some(digest), |digest| {
        host.commands
            .blocking_send(Command::FetchAvatar {
                peer: guest_id.clone(),
                digest,
            })
            .is_ok()
    });
    let Event::Avatar { peer, avatar } = wait_for(
        &host,
        |event| matches!(event, Event::Avatar { peer, .. } if peer == &guest_id),
    ) else {
        unreachable!()
    };
    chat_cache.receive(&peer, avatar);

    let context = egui::Context::default();
    crate::ui::theme::apply_theme(&context);
    let silent = paint(&context, &overlay_cache, &silent_members);
    assert_eq!(speaking_rings(&silent), 0);
    assert!(
        silent.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == "В")
        }),
        "The participant without a photo must keep their initial"
    );

    guest
        .commands
        .blocking_send(Command::Presence(Presence {
            speaking: true,
            ..Default::default()
        }))
        .unwrap();
    let speaking = guest_members(&host, &guest_id, true);
    let samples: Vec<i16> = (0..FRAME_SAMPLES)
        .map(|index| ((index as f32 * std::f32::consts::TAU / 64.0).sin() * 3000.0) as i16)
        .collect();
    let packet = VoiceEncoder::new()
        .unwrap()
        .encode(
            VoiceHeader {
                session: 1,
                sequence: 0,
            },
            &samples,
        )
        .unwrap();
    guest.audio.blocking_send(packet.clone()).unwrap();
    let (author, received) = host
        .audio_events
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    assert_eq!((author, received), (guest_id.clone(), packet));
    let active = paint(&context, &overlay_cache, &speaking);
    assert_eq!(speaking_rings(&active), 1);
    let ring_center = active
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Circle(circle)
                if circle.stroke.color == crate::ui::theme::success_color() =>
            {
                Some(circle.center)
            }
            _ => None,
        })
        .unwrap();
    assert!(
        context
            .tessellate(active.shapes, active.pixels_per_point)
            .iter()
            .any(|primitive| {
                matches!(&primitive.primitive, egui::epaint::Primitive::Mesh(mesh)
            if matches!(mesh.texture_id, egui::TextureId::Managed(id) if id > 0)
                && mesh.calc_bounds().center().distance(ring_center) < 1.0)
            }),
        "The speaking ring must surround a textured profile photo"
    );

    guest
        .commands
        .blocking_send(Command::Presence(Presence::default()))
        .unwrap();
    assert_eq!(
        speaking_rings(&paint(
            &context,
            &overlay_cache,
            &guest_members(&host, &guest_id, false)
        )),
        0
    );
    guest.stop_and_wait().unwrap();
    host.stop_and_wait().unwrap();
}
