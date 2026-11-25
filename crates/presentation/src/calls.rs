//! Renderer-independent state and effects for the call grid.

#[derive(Default)]
pub struct Model {
    fullscreen: bool,
    focused_stream: Option<String>,
}

pub enum Message<'a> {
    ToggleFullscreen,
    ExitFullscreen,
    ToggleFocus(String),
    ClearFocus,
    StreamRemovedFromGrid(&'a str),
    CallEnded,
}

#[derive(Debug, PartialEq, Eq)]
pub struct FullscreenEffect {
    pub enabled: bool,
    pub reveal_controls: bool,
}

impl Model {
    pub fn is_fullscreen(&self) -> bool {
        self.fullscreen
    }

    pub fn focused_stream(&self) -> Option<&str> {
        self.focused_stream.as_deref()
    }

    pub fn update(&mut self, message: Message<'_>) -> Option<FullscreenEffect> {
        match message {
            Message::ToggleFullscreen => {
                self.fullscreen = !self.fullscreen;
                return Some(FullscreenEffect {
                    enabled: self.fullscreen,
                    reveal_controls: true,
                });
            }
            Message::ExitFullscreen => return self.exit_fullscreen(),
            Message::ToggleFocus(stream) => {
                self.focused_stream =
                    (self.focused_stream() != Some(stream.as_str())).then_some(stream);
            }
            Message::ClearFocus => self.focused_stream = None,
            Message::StreamRemovedFromGrid(stream) => {
                if self.focused_stream() == Some(stream) {
                    self.focused_stream = None;
                }
            }
            Message::CallEnded => {
                self.focused_stream = None;
                return self.exit_fullscreen();
            }
        }
        None
    }

    fn exit_fullscreen(&mut self) -> Option<FullscreenEffect> {
        std::mem::take(&mut self.fullscreen).then_some(FullscreenEffect {
            enabled: false,
            reveal_controls: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggling_fullscreen_reveals_the_toolbar_and_automatic_exit_preserves_focus() {
        let mut model = Model::default();
        model.update(Message::ToggleFocus("stream".into()));

        for enabled in [true, false, true] {
            assert_eq!(
                model.update(Message::ToggleFullscreen),
                Some(FullscreenEffect {
                    enabled,
                    reveal_controls: true,
                })
            );
            assert_eq!(model.is_fullscreen(), enabled);
        }
        assert_eq!(
            model.update(Message::ExitFullscreen),
            Some(FullscreenEffect {
                enabled: false,
                reveal_controls: false,
            })
        );
        assert_eq!(model.update(Message::ExitFullscreen), None);
        assert_eq!(model.focused_stream(), Some("stream"));
    }

    #[test]
    fn only_removing_the_focused_stream_restores_the_grid() {
        let mut model = Model::default();
        assert_eq!(model.update(Message::ToggleFocus("first".into())), None);
        model.update(Message::ToggleFocus("second".into()));
        model.update(Message::StreamRemovedFromGrid("first"));
        assert_eq!(model.focused_stream(), Some("second"));
        model.update(Message::StreamRemovedFromGrid("second"));
        assert_eq!(model.focused_stream(), None);

        model.update(Message::ToggleFocus("first".into()));
        model.update(Message::ToggleFocus("first".into()));
        assert_eq!(model.focused_stream(), None);
        model.update(Message::ToggleFocus("first".into()));
        model.update(Message::ClearFocus);
        assert_eq!(model.focused_stream(), None);
    }

    #[test]
    fn ending_a_call_leaves_fullscreen_and_restores_the_grid() {
        let mut model = Model::default();
        model.update(Message::ToggleFullscreen);
        model.update(Message::ToggleFocus("stream".into()));

        assert_eq!(
            model.update(Message::CallEnded),
            Some(FullscreenEffect {
                enabled: false,
                reveal_controls: false,
            })
        );
        assert!(!model.is_fullscreen());
        assert_eq!(model.focused_stream(), None);
        assert_eq!(model.update(Message::CallEnded), None);
    }
}
