use super::preview_cache::{self, TextureCache};
use crate::localization::tr;
use crate::{media::image_preview, networking::vpn_bypass, ui::theme};
use eframe::egui;
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use reqwest::Url;
use std::time::Duration;

const MAX_CARDS: usize = 3;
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
    covers: TextureCache<String>,
}

impl VideoPreviews {
    pub(crate) fn poll(&mut self, context: &egui::Context) {
        self.covers.poll(context);
    }

    pub(crate) fn show(&mut self, interface: &mut egui::Ui, text: &str) {
        for link in links(text) {
            egui::Frame::new()
                .fill(theme::surface_color())
                .corner_radius(8)
                .inner_margin(10)
                .show(interface, |interface| {
                    interface.strong(if link.youtube_id.is_some() {
                        "YouTube"
                    } else {
                        tr!(linked_video)
                    });
                    if let Some(id) = &link.youtube_id {
                        self.show_cover(interface, id);
                    } else if let Some(host) = link.url.host_str() {
                        interface
                            .add(egui::Label::new(egui::RichText::new(host).small().weak()).wrap());
                    }
                    if interface
                        .small_button(tr!(open_video))
                        .on_hover_text(link.url.as_str())
                        .clicked()
                    {
                        interface
                            .ctx()
                            .open_url(egui::OpenUrl::new_tab(link.url.as_str()));
                    }
                });
        }
    }

    fn show_cover(&mut self, interface: &mut egui::Ui, id: &String) {
        let result = self.covers.get(id);
        if let Some(Some(texture)) = result {
            preview_cache::show_image(interface, texture);
            return;
        }
        let retry = result.is_some();
        if self.covers.is_pending(id) {
            interface.spinner();
            return;
        }
        let allowed = !vpn_bypass::enabled();
        let tooltip = if allowed {
            tr!(load_youtube_thumbnail_only)
        } else {
            tr!(thumbnail_loading_is_unavailable_while_vpn_bypass_is_on)
        };
        if interface
            .add_enabled(
                allowed,
                egui::Button::new(if retry {
                    tr!(retry_loading_thumbnail)
                } else {
                    tr!(show_thumbnail)
                })
                .small(),
            )
            .on_disabled_hover_text(tooltip)
            .on_hover_text(tooltip)
            .clicked()
        {
            let video_id = id.clone();
            if retry {
                self.covers.invalidate(|key| key == id);
            }
            let accepted = self
                .covers
                .request(interface.ctx(), id.clone(), move || fetch_cover(&video_id));
            if !accepted {
                interface.small(tr!(wait_for_the_other_thumbnails_to_load));
            }
        }
    }
}

fn fetch_cover(video_id: &str) -> Option<image::RgbaImage> {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?
        .block_on(async {
            let client = reqwest::Client::builder()
                .https_only(true)
                .timeout(Duration::from_secs(8))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .ok()?;
            let mut response = client
                .get(format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg"))
                .send()
                .await
                .ok()?;
            if !response.status().is_success()
                || response
                    .content_length()
                    .is_some_and(|size| size > MAX_COVER_BYTES as u64)
            {
                return None;
            }
            let mut jpeg = Vec::new();
            while let Some(chunk) = response.chunk().await.ok()? {
                if chunk.len() > MAX_COVER_BYTES - jpeg.len() {
                    return None;
                }
                jpeg.extend_from_slice(&chunk);
            }
            image_preview::decode(&jpeg, 1024, 8 * 1024 * 1024)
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
