use crate::media::screen::Source;
use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum SourceSelection {
    #[default]
    FollowVideo,
    AllApplications,
    OtherWindow,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CaptureSource {
    AllApplications,
    Window(String),
}

impl SourceSelection {
    pub(crate) const ALL: [Self; 3] = [Self::FollowVideo, Self::AllApplications, Self::OtherWindow];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::FollowVideo => "Звук выбранного экрана или окна",
            Self::AllApplications => "Все приложения, кроме Campfire",
            Self::OtherWindow => "Звук другого приложения",
        }
    }

    pub(crate) fn resolve(self, video: &Source, window: Option<&str>) -> Result<CaptureSource> {
        Ok(match self {
            Self::FollowVideo => match video {
                Source::Window(window) => CaptureSource::Window(window.clone()),
                _ => CaptureSource::AllApplications,
            },
            Self::AllApplications => CaptureSource::AllApplications,
            Self::OtherWindow => CaptureSource::Window(
                window
                    .filter(|window| !window.is_empty())
                    .ok_or_else(|| anyhow::anyhow!("Выбери окно приложения для передачи звука"))?
                    .to_owned(),
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_selection_never_falls_back_from_an_unselected_application_to_all_audio() {
        let video = Source::Window("window:123".into());
        assert_eq!(
            SourceSelection::FollowVideo.resolve(&video, None).unwrap(),
            CaptureSource::Window("window:123".into())
        );
        assert_eq!(
            SourceSelection::AllApplications
                .resolve(&video, None)
                .unwrap(),
            CaptureSource::AllApplications
        );
        assert!(SourceSelection::OtherWindow.resolve(&video, None).is_err());
        assert_eq!(
            SourceSelection::OtherWindow
                .resolve(&Source::Display(None), Some("window:456"))
                .unwrap(),
            CaptureSource::Window("window:456".into())
        );
        for selection in SourceSelection::ALL {
            let restored: SourceSelection =
                serde_json::from_str(&serde_json::to_string(&selection).unwrap()).unwrap();
            assert!(restored == selection);
        }
    }
}
