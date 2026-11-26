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
                        self.show_youtube(interface, id, link.url.as_str());
                    } else {
                        interface.strong(tr!(linked_video));
                        if let Some(host) = link.url.host_str() {
                            interface.label(egui::RichText::new(host).small().weak());
                        }
                    }
                    if interface.small_button(tr!(open_video_in_browser)).clicked() {
                        open_browser(interface.ctx(), link.url.as_str());
                    }
                });
        }
    }

    fn show_youtube(&mut self, interface: &mut egui::Ui, id: &str, url: &str) {
        let heading = interface.label(egui::RichText::new("YouTube").small().weak());
        let cached = self.covers.get_preview_matching(|key| key == id);
        let mut play = false;
        match cached {
            Some(Some(preview)) => {
                let metadata = &preview.metadata;
                if !metadata.author_name.is_empty() {
                    interface.label(egui::RichText::new(&metadata.author_name).small().strong());
                }
                if !metadata.title.is_empty() {
                    interface.label(egui::RichText::new(&metadata.title).strong());
                }
                if let Some(texture) = &preview.texture {
                    let image = preview_cache::show_image(interface, texture);
                    let center = image.rect.center();
                    interface.painter().circle_filled(
                        center,
                        20.0,
                        egui::Color32::from_black_alpha(185),
                    );
                    interface.painter().add(egui::Shape::convex_polygon(
                        vec![
                            center + egui::vec2(-5.0, -8.0),
                            center + egui::vec2(8.0, 0.0),
                            center + egui::vec2(-5.0, 8.0),
                        ],
                        egui::Color32::WHITE,
                        egui::Stroke::NONE,
                    ));
                    play |= image
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(tr!(play_video_in_chat))
                        .clicked();
                }
            }
            Some(None) => {
                interface.small(if crate::networking::vpn_bypass::enabled() {
                    tr!(youtube_preview_unavailable_on_selected_adapter)
                } else {
                    tr!(youtube_preview_unavailable)
                });
                if interface.small_button(tr!(retry_youtube_preview)).clicked() {
                    self.covers.invalidate(|key| key == id);
                    interface.ctx().request_repaint();
                }
            }
            None if !interface.is_sizing_pass() && interface.is_rect_visible(heading.rect) => {
                let video_id = id.to_owned();
                self.covers
                    .request_preview(interface.ctx(), video_id.clone(), move || {
                        fetch_preview(&video_id)
                    });
            }
            None => {}
        }
        if play || interface.small_button(tr!(play_video_in_chat)).clicked() {
            self.player.open(id, url);
        }
    }
}

pub(super) fn open_browser(context: &egui::Context, url: &str) {
    context.open_url(egui::OpenUrl::new_tab(url));
}

pub(super) async fn limited_body(mut response: reqwest::Response, limit: usize) -> Option<Vec<u8>> {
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
            let builder = reqwest::Client::builder()
                .https_only(true)
                .timeout(Duration::from_secs(10))
                .redirect(reqwest::redirect::Policy::none());
            #[cfg(any(windows, target_os = "linux"))]
            let route = super::youtube_route::YoutubeRoute::start().await.ok()?;
            #[cfg(any(windows, target_os = "linux"))]
            let builder = match &route {
                Some(route) => route.configure(builder).ok()?,
                None => builder,
            };
            let client = builder.build().ok()?;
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
