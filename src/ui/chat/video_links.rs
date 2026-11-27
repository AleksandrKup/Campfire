use super::preview_cache::{self, TextureCache};
use crate::localization::tr;
use crate::{media::image_preview, ui::theme};
use eframe::egui;
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use reqwest::Url;
use std::time::Duration;

const MAX_CARDS: usize = 3;
const MAX_METADATA_BYTES: usize = 32 * 1024;
const MAX_COVER_BYTES: usize = 256 * 1024;

#[derive(Debug)]
struct VideoLink {
    url: Url,
    youtube_id: Option<String>,
}

impl VideoLink {
    fn parse(candidate: &str) -> Option<Self> {
        if candidate.len() > 2048 || candidate.chars().any(char::is_control) {
            return None;
        }
        let url = Url::parse(candidate).ok()?;
        if !matches!(url.scheme(), "https" | "http")
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return None;
        }
        let host = url.host_str()?;
        let youtube_id = match (host, url.path()) {
            ("youtube.com" | "www.youtube.com" | "m.youtube.com", "/watch") => url
                .query_pairs()
                .find_map(|(key, value)| (key == "v").then(|| value.into_owned())),
            ("youtu.be", path) => Some(path.trim_start_matches('/').to_owned()),
            ("youtube.com" | "www.youtube.com" | "m.youtube.com", path) => path
                .strip_prefix("/shorts/")
                .or_else(|| path.strip_prefix("/live/"))
                .or_else(|| path.strip_prefix("/embed/"))
                .map(str::to_owned),
            _ => None,
        }
        .filter(|id| {
            url.port().is_none()
                && id.len() == 11
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        });
        let direct_video = url.path().rsplit_once('.').is_some_and(|(_, extension)| {
            ["mp4", "webm", "mov", "m4v", "ogv"]
                .iter()
                .any(|format| extension.eq_ignore_ascii_case(format))
        });
        (youtube_id.is_some() || direct_video).then_some(Self { url, youtube_id })
    }
}

fn links(text: &str) -> Vec<VideoLink> {
    const LINK_PREFIXES: [&str; 2] = ["http://", "https://"];
    if !LINK_PREFIXES.iter().any(|prefix| text.contains(prefix)) {
        return Vec::new();
    }
    let mut cards: Vec<VideoLink> = Vec::new();
    let mut hidden_text = 0_u32;
    let mut push_link = |candidate: &str| {
        if cards.len() < MAX_CARDS
            && let Some(link) = VideoLink::parse(candidate)
            && !cards.iter().any(|existing| {
                existing.url == link.url
                    || link.youtube_id.is_some() && existing.youtube_id == link.youtube_id
            })
        {
            cards.push(link);
        }
    };
    for event in Parser::new(text) {
        match event {
            Event::Start(Tag::Link { dest_url, .. }) => {
                if hidden_text == 0 {
                    push_link(&dest_url);
                }
                hidden_text += 1;
            }
            Event::Start(Tag::CodeBlock(_) | Tag::Image { .. }) => hidden_text += 1,
            Event::End(TagEnd::CodeBlock | TagEnd::Link | TagEnd::Image) => {
                hidden_text = hidden_text.saturating_sub(1);
            }
            Event::Text(fragment) if hidden_text == 0 => {
                for candidate in fragment.split_whitespace() {
                    let candidate = candidate.trim_start_matches(['(', '[', '{', '\'', '"']);
                    if LINK_PREFIXES
                        .iter()
                        .any(|prefix| candidate.starts_with(prefix))
                    {
                        push_link(
                            candidate.trim_end_matches([')', ']', '}', '.', ',', '!', '\'', '"']),
                        );
                    }
                }
            }
            _ => {}
        }
    }
    cards
}

#[derive(Default)]
pub(crate) struct VideoPreviews {
    covers: TextureCache<String, 24, YoutubeMetadata>,
    player: super::youtube_player::YoutubePlayer,
}

#[derive(Default, serde::Deserialize)]
struct YoutubeMetadata {
    #[serde(default)]
    title: String,
    #[serde(default)]
    author_name: String,
}

impl VideoPreviews {
    pub(crate) fn poll(&mut self, context: &egui::Context) {
        self.covers.poll(context);
    }

    pub(crate) fn draw_player(
        &mut self,
        context: &egui::Context,
        frame: &eframe::Frame,
        profile: &std::path::Path,
    ) {
        self.player.draw(context, frame, profile);
    }

    pub(crate) fn player_is_open(&self) -> bool {
        self.player.is_open()
    }

    pub(crate) fn close_player(&mut self) {
        self.player.close();
    }

    pub(crate) fn show(&mut self, interface: &mut egui::Ui, text: &str) {
        for link in links(text) {
            egui::Frame::new()
                .fill(theme::surface_color())
                .corner_radius(8)
                .inner_margin(10)
                .show(interface, |interface| {
                    interface.set_max_width(interface.available_width().min(380.0));
                    if let Some(id) = &link.youtube_id {
                        self.show_youtube(interface, id);
                    } else {
                        interface.strong(tr!(linked_video));
                        if let Some(host) = link.url.host_str() {
                            interface.label(egui::RichText::new(host).small().weak());
                        }
                    }
                });
        }
    }

    fn show_youtube(&mut self, interface: &mut egui::Ui, id: &str) {
        let heading = interface.label(egui::RichText::new("YouTube").small().weak());
        let cached = self.covers.get_preview_matching(|key| key == id);
        let cover = match cached {
            Some(Some(preview)) => {
                let metadata = &preview.metadata;
                if !metadata.author_name.is_empty() {
                    interface.label(egui::RichText::new(&metadata.author_name).small().strong());
                }
                if !metadata.title.is_empty() {
                    interface.label(egui::RichText::new(&metadata.title).strong());
                }
                preview
                    .texture
                    .as_ref()
                    .map(|texture| preview_cache::show_image(interface, texture))
            }
            Some(None) => {
                interface.small(tr!(youtube_preview_unavailable));
                if interface.small_button(tr!(retry_youtube_preview)).clicked() {
                    self.covers.invalidate(|key| key == id);
                    interface.ctx().request_repaint();
                }
                None
            }
            None if !interface.is_sizing_pass() && interface.is_rect_visible(heading.rect) => {
                let video_id = id.to_owned();
                self.covers
                    .request_preview(interface.ctx(), video_id.clone(), move || {
                        fetch_preview(&video_id)
                    });
                None
            }
            None => None,
        };
        let preview = cover.unwrap_or_else(|| {
            let width = interface.available_width().clamp(1.0, 380.0);
            let (rect, response) = interface
                .allocate_exact_size(egui::vec2(width, width * 9.0 / 16.0), egui::Sense::click());
            interface
                .painter()
                .rect_filled(rect, 6.0, interface.visuals().extreme_bg_color);
            response
        });
        if play_on_preview(interface, preview) {
            self.player.open(id);
        }
    }
}

fn play_on_preview(interface: &egui::Ui, preview: egui::Response) -> bool {
    let label = tr!(play_video_in_chat);
    preview.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, preview.enabled(), label)
    });
    let center = preview.rect.center();
    let radius = 20.0_f32.min(preview.rect.size().min_elem() / 2.0);
    let painter = interface.painter();
    let preview = preview
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(label);
    let opacity = if preview.hovered() { 220 } else { 185 };
    painter.circle_filled(center, radius, egui::Color32::from_black_alpha(opacity));
    painter.add(egui::Shape::convex_polygon(
        vec![
            center + egui::vec2(-0.25, -0.4) * radius,
            center + egui::vec2(0.4, 0.0) * radius,
            center + egui::vec2(-0.25, 0.4) * radius,
        ],
        egui::Color32::WHITE,
        egui::Stroke::NONE,
    ));
    crate::ui::keyboard::focus_outline(interface, &preview, 2.0, theme::accent_color());
    preview.clicked()
}

async fn limited_body(mut response: reqwest::Response, limit: usize) -> Option<Vec<u8>> {
    if !response.status().is_success()
        || response
            .content_length()
            .is_some_and(|size| size > limit as u64)
    {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > limit - bytes.len() {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    Some(bytes)
}

fn bounded_display(value: &str, max_chars: usize) -> String {
    value
        .chars()
        .filter(|character| !character.is_control())
        .take(max_chars)
        .collect()
}

fn fetch_preview(video_id: &str) -> Option<(YoutubeMetadata, Option<image::RgbaImage>)> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?
        .block_on(async {
            let client = reqwest::Client::builder()
                .https_only(true)
                .timeout(Duration::from_secs(10))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .ok()?;
            let metadata = async {
                let mut endpoint = Url::parse("https://www.youtube.com/oembed").ok()?;
                endpoint
                    .query_pairs_mut()
                    .append_pair(
                        "url",
                        &format!("https://www.youtube.com/watch?v={video_id}"),
                    )
                    .append_pair("format", "json");
                let response = client.get(endpoint).send().await.ok()?;
                let bytes = limited_body(response, MAX_METADATA_BYTES).await?;
                let mut metadata: YoutubeMetadata = serde_json::from_slice(&bytes).ok()?;
                metadata.title = bounded_display(&metadata.title, 200);
                metadata.author_name = bounded_display(&metadata.author_name, 100);
                Some(metadata)
            };
            let thumbnail = async {
                let response = client
                    .get(format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg"))
                    .send()
                    .await
                    .ok()?;
                let bytes = limited_body(response, MAX_COVER_BYTES).await?;
                image_preview::decode(&bytes, 1024, 8 * 1024 * 1024)
            };
            let (metadata, texture) = tokio::join!(metadata, thumbnail);
            if metadata.is_none() && texture.is_none() {
                return None;
            }
            Some((metadata.unwrap_or_default(), texture))
        })
}

#[cfg(all(test, any(windows, target_os = "linux")))]
pub(super) fn full_preview_available(video_id: &str) -> bool {
    fetch_preview(video_id).is_some_and(|(metadata, cover)| {
        !metadata.title.is_empty() && !metadata.author_name.is_empty() && cover.is_some()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicking_the_play_icon_on_the_cover_opens_the_player() {
        const VIDEO_ID: &str = "M7lc1UVf-VE";
        let context = egui::Context::default();
        let mut previews = VideoPreviews::default();
        assert!(
            previews
                .covers
                .request_preview(&context, VIDEO_ID.into(), || {
                    Some((
                        YoutubeMetadata::default(),
                        Some(image::RgbaImage::new(320, 180)),
                    ))
                })
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while previews
            .covers
            .get_preview_matching(|key| key == VIDEO_ID)
            .is_none()
        {
            assert!(
                std::time::Instant::now() < deadline,
                "Cover fixture never loaded"
            );
            previews.poll(&context);
            std::thread::sleep(Duration::from_millis(1));
        }
        let link = format!("https://youtu.be/{VIDEO_ID}");
        let mut render = |events| {
            let output = context.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |interface| previews.show(interface, &link),
            );
            (output, previews.player_is_open())
        };
        let (mut initial, opened) = render(Vec::new());
        assert!(!opened);
        assert!(!initial.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == tr!(play_video_in_chat))
        }));
        let center = initial
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Circle(circle) if circle.radius == 20.0 => Some(circle.center),
                _ => None,
            })
            .expect("Play icon on the cover");
        initial.textures_delta.clear();
        let click = |pressed| {
            vec![
                egui::Event::PointerMoved(center),
                egui::Event::PointerButton {
                    pos: center,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        render(click(true)).0.textures_delta.clear();
        let (mut clicked, opened) = render(click(false));
        assert!(opened);
        assert!(clicked.platform_output.commands.is_empty());
        clicked.textures_delta.clear();
    }

    #[test]
    fn cards_accept_video_links_and_ignore_duplicates_code_and_fake_youtube_hosts() {
        let message = "[Видео](https://www.youtube.com/watch?v=7lCDEYXw3mM) \
            https://youtu.be/7lCDEYXw3mM, https://youtube.com/shorts/Dn_w8yJWCnE \
            `https://youtu.be/aaaaaaaaaaa` https://youtube.com.example/watch?v=bbbbbbbbbbb \
            https://example.org/movie.MP4?download=1";
        let cards = links(message);
        assert_eq!(cards.len(), 3);
        assert_eq!(cards[0].youtube_id.as_deref(), Some("7lCDEYXw3mM"));
        assert_eq!(cards[1].youtube_id.as_deref(), Some("Dn_w8yJWCnE"));
        assert_eq!(cards[2].url.host_str(), Some("example.org"));
        assert!(links("    https://youtu.be/aaaaaaaaaaa\n").is_empty());
        assert!(links("https://youtube.com:444/watch?v=bbbbbbbbbbb").is_empty());
        assert!(links("https://someone@site.test/movie.mp4").is_empty());
    }
}
