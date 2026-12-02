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
    let message = RoomMessage {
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
    };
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
