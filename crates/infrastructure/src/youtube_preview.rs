//! Bounded downloads from YouTube's two fixed HTTPS endpoints, using system routing.
use campfire_application::chat::{
    ImagePixels,
    web::{VideoId, VideoPreview, WebError},
};
use serde::Deserialize;
use std::time::Duration;

#[derive(Default, Deserialize)]
struct Metadata {
    #[serde(default)]
    title: String,
    #[serde(default)]
    author_name: String,
}

async fn body(mut response: reqwest::Response, limit: usize) -> Option<Vec<u8>> {
    if !response.status().is_success()
        || response
            .content_length()
            .is_some_and(|len| len > limit as u64)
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

pub async fn fetch(id: VideoId) -> Result<VideoPreview, WebError> {
    static CLIENT: std::sync::OnceLock<Result<reqwest::Client, reqwest::Error>> =
        std::sync::OnceLock::new();
    let client = CLIENT
        .get_or_init(|| {
            let _ = rustls::crypto::ring::default_provider().install_default();
            reqwest::Client::builder()
                .https_only(true)
                .timeout(Duration::from_secs(10))
                .redirect(reqwest::redirect::Policy::none())
                .build()
        })
        .as_ref()
        .map_err(|_| WebError::Preview)?;
    let id = id.as_str();
    let metadata = async {
        let mut endpoint = reqwest::Url::parse("https://www.youtube.com/oembed").ok()?;
        endpoint
            .query_pairs_mut()
            .append_pair("url", &format!("https://www.youtube.com/watch?v={id}"))
            .append_pair("format", "json");
        let bytes = body(client.get(endpoint).send().await.ok()?, 32 * 1024).await?;
        serde_json::from_slice::<Metadata>(&bytes).ok()
    };
    let image = async {
        let url = format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg");
        let bytes = body(client.get(url).send().await.ok()?, 256 * 1024).await?;
        tokio::task::spawn_blocking(move || {
            let image = crate::attachment_preview::decode(&bytes, 1024, 8 * 1024 * 1024)?;
            Some(ImagePixels {
                width: image.width(),
                height: image.height(),
                rgba: image.into_raw().into(),
            })
        })
        .await
        .ok()?
    };
    let (metadata, cover) = tokio::join!(metadata, image);
    if metadata.is_none() && cover.is_none() {
        return Err(WebError::Preview);
    }
    let metadata = metadata.unwrap_or_default();
    Ok(VideoPreview {
        title: clean(metadata.title, 200),
        channel: clean(metadata.author_name, 100),
        cover,
    })
}
fn clean(value: String, max: usize) -> String {
    value
        .chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect()
}
