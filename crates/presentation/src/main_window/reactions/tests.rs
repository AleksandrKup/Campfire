use super::*;
use iced::{
    Event, Rectangle, Size,
    advanced::{Layout, Shell, clipboard, layout, renderer, widget::Tree},
    mouse,
};

#[test]
fn every_menu_and_counter_reaction_renders_colored_emoji_instead_of_text_glyphs() {
    use renderer::Headless;
    appearance::configure_system_fonts();
    let message = sample_message();
    let theme = appearance::theme(Default::default());
    let capture_path = std::env::var_os("CAMPFIRE_REACTIONS_CAPTURE");
    let mut capture = capture_path.as_ref().map(|_| vec![0_u8; 600 * 120 * 4]);
    for (column, emoji) in ReactionEmoji::ALL.into_iter().enumerate() {
        for (row_index, (size, count)) in [(18, None), (13, Some(12))].into_iter().enumerate() {
            let mut element = reaction_button(&message, emoji, false, count, size, true);
            let mut renderer =
                iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, 16.into()));
            let mut tree = Tree::new(element.as_widget());
            let viewport = Rectangle::with_size(Size::new(100.0, 60.0));
            let node = element.as_widget_mut().layout(
                &mut tree,
                &renderer,
                &layout::Limits::new(Size::ZERO, viewport.size()),
            );
            element.as_widget_mut().update(
                &mut tree,
                &Event::Window(iced::window::Event::RedrawRequested(
                    std::time::Instant::now(),
                )),
                Layout::new(&node),
                mouse::Cursor::Unavailable,
                &renderer,
                &mut clipboard::Null,
                &mut Shell::new(&mut Vec::new()),
                &viewport,
            );
            element.as_widget().draw(
                &tree,
                &mut renderer,
                &theme,
                &renderer::Style {
                    text_color: appearance::TEXT,
                },
                Layout::new(&node),
                mouse::Cursor::Unavailable,
                &viewport,
            );
            let row = Layout::new(&node).children().next().unwrap();
            let emoji_bounds = row.children().next().unwrap().bounds();
            let iced::Renderer::Secondary(renderer) = &mut renderer else {
                unreachable!()
            };
            let pixels = renderer.screenshot(Size::new(100, 60), 1.0, theme.palette().background);
            if let Some(capture) = &mut capture {
                for y in 0..60 {
                    let start = ((row_index * 60 + y) * 600 + column * 100) * 4;
                    capture[start..start + 400].copy_from_slice(&pixels[y * 400..(y + 1) * 400]);
                }
            }
            let mut colored_pixels = 0;
            for y in emoji_bounds.y.floor() as usize
                ..(emoji_bounds.y + emoji_bounds.height).ceil().min(60.0) as usize
            {
                for x in emoji_bounds.x.floor() as usize
                    ..(emoji_bounds.x + emoji_bounds.width).ceil().min(100.0) as usize
                {
                    let pixel = &pixels[(y * 100 + x) * 4..][..3];
                    let maximum = *pixel.iter().max().unwrap();
                    let minimum = *pixel.iter().min().unwrap();
                    // Neutral UI text (including tinted MUTED) and missing-glyph
                    // squares cannot satisfy this colorfulness requirement.
                    if maximum > 150 && maximum - minimum > 60 {
                        colored_pixels += 1;
                    }
                }
            }
            assert!(
                colored_pixels >= 10,
                "{emoji:?}, {size}px, count={count:?}: only {colored_pixels} colored glyph pixels; check the platform emoji font and VS16 shaping"
            );
            assert_eq!(
                row.children().count(),
                if count.is_some() { 2 } else { 1 },
                "counts must remain separate text with the ordinary UI font"
            );
        }
    }
    if let (Some(path), Some(capture)) = (capture_path, capture) {
        std::fs::write(path, capture).unwrap();
    }
}

fn sample_message() -> RoomMessage {
    RoomMessage {
        author_id: "author".into(),
        id: "message".into(),
        author: "Friend".into(),
        text: "Reaction sample".into(),
        timestamp: 0,
        edited: false,
        media: None,
        media_payload: None,
        channel: Default::default(),
        own: false,
        deleted: false,
        editable: false,
        reply_to: None,
        reactions: vec![],
        attachments: vec![],
    }
}

#[test]
fn reaction_author_names_survive_disconnects_and_use_friends_or_loaded_history() {
    use campfire_application::contacts::{Event, Friend};

    let author = "a".repeat(64);
    let mut controls = Controls::default();
    let mut contacts = contacts::Panel::default();
    assert_eq!(
        controls.author_name(&author, &[], &contacts),
        crate::localization::tr!(member)
    );

    let mut message = sample_message();
    message.author_id = author.clone();
    message.author = "Name from history".into();
    message.timestamp = 20;
    controls.remember_message(&message);
    message.author = "Older name".into();
    message.timestamp = 10;
    controls.remember_message(&message);
    assert_eq!(
        controls.author_name(&author, &[], &contacts),
        "Name from history"
    );

    contacts.apply(Event::Friends(vec![Friend {
        room_peer: author.clone(),
        avatar: None,
        id: [7; 32],
        name: "Saved friend".into(),
    }]));
    assert_eq!(
        controls.author_name(&author, &[], &contacts),
        "Saved friend"
    );

    let mut members = vec![RoomParticipant {
        advertises_avatar: false,
        id: author.clone(),
        name: "Current room name".into(),
        presence: Default::default(),
        avatar: None,
        voice_channel: None,
        voice_activity: campfire_application::voice::PeerActivity {
            speaking: false,
            muted: false,
            deafened: false,
            gain_percent: 100,
        },
        local: false,
        ring_allowed: true,
        contact: None,
        can_add_friend: false,
        sharing: false,
    }];
    controls.remember_members(&members);
    assert_eq!(
        controls.author_name(&author, &members, &contacts),
        "Current room name"
    );
    // A disconnected non-friend retains the name observed in this room.
    contacts.apply(Event::Friends(vec![]));
    members.clear();
    controls.remember_members(&members);
    message.timestamp = 100;
    message.author = "Historical profile name".into();
    controls.remember_message(&message);
    assert_eq!(
        controls.author_name(&author, &members, &contacts),
        "Current room name"
    );

    // Opening another room resets this room's name cache.
    controls = Controls::default();
    message.author = " ".into();
    controls.remember_message(&message);
    assert_eq!(
        controls.author_name(&author, &[], &contacts),
        crate::localization::tr!(member)
    );
}

#[test]
fn reaction_authors_tooltip_is_opaque_and_wrapped_in_every_theme() {
    use campfire_application::{
        chat::room_reactions::ReactionCount,
        profile::preferences::{Appearance, ThemeChoice},
    };
    use iced::{Color, Point, Vector};
    use renderer::Headless;

    // Hover the actual reaction counter, not a separately styled test container.
    // Two contrasting backdrops expose any text or pixels leaking through it.
    let mut message = sample_message();
    message.reactions.push(ReactionCount {
        emoji: ReactionEmoji::Heart,
        count: 12,
        own: false,
        actors: (0..12).map(|index| format!("author{index:02}")).collect(),
    });
    for theme_choice in ThemeChoice::ALL {
        let theme = appearance::theme(Appearance {
            theme: theme_choice,
            ..Default::default()
        });
        let controls = Controls::default();
        let mut element = controls
            .view(&message, true, &[], &contacts::Panel::default())
            .unwrap();
        let mut renderer =
            iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, 16.into()));
        let mut tree = Tree::new(element.as_widget());
        let viewport = Rectangle::with_size(Size::new(800.0, 400.0));
        let node = element
            .as_widget_mut()
            .layout(
                &mut tree,
                &renderer,
                &layout::Limits::new(Size::ZERO, viewport.size()),
            )
            .move_to(Point::new(240.0, 220.0));
        let cursor = mouse::Cursor::Available(node.bounds().position() + Vector::new(8.0, 8.0));
        element.as_widget_mut().update(
            &mut tree,
            &Event::Mouse(mouse::Event::CursorMoved {
                position: cursor.position().unwrap(),
            }),
            Layout::new(&node),
            cursor,
            &renderer,
            &mut clipboard::Null,
            &mut Shell::new(&mut Vec::new()),
            &viewport,
        );
        let mut overlay = element
            .as_widget_mut()
            .overlay(
                &mut tree,
                Layout::new(&node),
                &renderer,
                &viewport,
                Vector::ZERO,
            )
            .expect("hovering a reaction must show its authors");
        let overlay_node = overlay.as_overlay_mut().layout(&renderer, viewport.size());
        // The row and tooltip use overlay groups with viewport-sized nodes.
        // The first smaller node is the visible padded tooltip itself.
        fn popup_bounds(node: &layout::Node, viewport: Size) -> Option<Rectangle> {
            if node.size().width < viewport.width && node.size().height < viewport.height {
                return Some(node.bounds());
            }
            node.children()
                .iter()
                .find_map(|child| popup_bounds(child, viewport))
        }
        let bounds = popup_bounds(&overlay_node, viewport.size()).unwrap();
        assert!(bounds.width <= 296.0, "{theme_choice:?}: {bounds:?}");
        assert!(
            bounds.height > 32.0,
            "authors must wrap onto multiple lines"
        );
        overlay.as_overlay().draw(
            &mut renderer,
            &theme,
            &renderer::Style {
                text_color: appearance::TEXT,
            },
            Layout::new(&overlay_node),
            cursor,
        );
        let iced::Renderer::Secondary(renderer) = &mut renderer else {
            unreachable!()
        };
        let first = renderer.screenshot(Size::new(800, 400), 1.0, Color::from_rgb8(255, 0, 255));
        let second = renderer.screenshot(Size::new(800, 400), 1.0, Color::from_rgb8(0, 255, 0));
        let mut readable_text_pixels = 0;
        // Exclude the deliberately rounded outer corners, but include padding
        // and spaces between names: those must also obscure the chat below.
        for y in (bounds.y + 8.0).ceil() as usize..(bounds.y + bounds.height - 8.0).floor() as usize
        {
            for x in
                (bounds.x + 8.0).ceil() as usize..(bounds.x + bounds.width - 8.0).floor() as usize
            {
                let offset = (y * 800 + x) * 4;
                let pixel = &first[offset..offset + 4];
                assert_eq!(
                    pixel,
                    &second[offset..offset + 4],
                    "{theme_choice:?}: background leaks through the authors at {x},{y}"
                );
                if pixel[..3].iter().all(|value| *value > 180) {
                    readable_text_pixels += 1;
                }
            }
        }
        assert!(readable_text_pixels > 100, "author labels must be rendered");
    }
}
