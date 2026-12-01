use super::appearance;
use campfire_application::{
    contacts::RoomParticipant,
    room::RoomWorkspace,
    session::SessionId,
    voice::{MAX_PEER_GAIN_PERCENT, PeerGain, PeerGainError},
};
use iced::{
    Element, Length,
    widget::{button, column, container, row, slider, text},
};

#[derive(Clone, Copy)]
pub struct ParticipantVoiceCopy {
    pub gain: &'static str,
    pub speaking: &'static str,
    pub muted: &'static str,
    pub deafened: &'static str,
    pub close: &'static str,
    pub failure: &'static str,
}

#[derive(Clone, Debug)]
pub(super) enum Message {
    Open(String, u16),
    Edit(u16),
    Save,
    Close,
}

#[derive(Default)]
pub(super) struct Panel {
    editor: Option<Editor>,
}

struct Editor {
    peer: String,
    percent: u16,
    pending: bool,
    failed: bool,
}

impl Panel {
    pub(super) fn is_open(&self) -> bool {
        self.editor.is_some()
    }

    pub(super) fn close(&mut self) {
        self.editor = None;
    }

    pub(super) fn update(
        &mut self,
        message: Message,
        session: Option<SessionId>,
        workspace: &mut impl RoomWorkspace,
    ) {
        match message {
            Message::Open(peer, percent) => {
                self.editor = Some(Editor {
                    peer,
                    percent,
                    pending: false,
                    failed: false,
                });
            }
            Message::Edit(percent) => {
                if let Some(editor) = self.editor.as_mut().filter(|editor| !editor.pending) {
                    editor.percent = percent;
                    editor.failed = false;
                }
            }
            Message::Save => {
                if let (Some(session), Some(editor)) = (
                    session,
                    self.editor.as_mut().filter(|editor| !editor.pending),
                ) {
                    editor.pending = workspace
                        .set_peer_voice_gain(
                            session,
                            PeerGain {
                                peer: editor.peer.clone(),
                                percent: editor.percent,
                            },
                        )
                        .is_ok();
                    editor.failed = !editor.pending;
                }
            }
            Message::Close => self.close(),
        }
    }

    pub(super) fn apply(
        &mut self,
        members: &mut [RoomParticipant],
        result: Result<PeerGain, PeerGainError>,
    ) {
        match result {
            Ok(gain) => {
                if let Some(member) = members.iter_mut().find(|member| member.id == gain.peer) {
                    member.voice_activity.gain_percent = gain.percent;
                }
                if let Some(editor) = self
                    .editor
                    .as_mut()
                    .filter(|editor| editor.peer == gain.peer)
                {
                    editor.pending = false;
                }
            }
            Err(_) => {
                if let Some(editor) = &mut self.editor {
                    editor.pending = false;
                    editor.failed = true;
                }
            }
        }
    }

    pub(super) fn dialog<'a>(
        &'a self,
        members: &'a [RoomParticipant],
        copy: ParticipantVoiceCopy,
    ) -> Option<Element<'a, Message>> {
        let editor = self.editor.as_ref()?;
        let member = members.iter().find(|member| member.id == editor.peer)?;
        let mut body = column![
            text(copy.gain).size(21),
            row![
                text(&member.name).width(Length::Fill),
                text(format!("{}%", editor.percent))
            ]
            .spacing(8),
            slider(0..=MAX_PEER_GAIN_PERCENT, editor.percent, Message::Edit)
                .style(appearance::fields::slider)
                .on_release(Message::Save),
        ]
        .spacing(13);
        if editor.failed {
            body = body.push(text(copy.failure).color(appearance::DANGER));
        }
        Some(
            container(
                body.push(
                    button(copy.close)
                        .style(appearance::quiet)
                        .on_press_maybe((!editor.pending).then_some(Message::Close)),
                ),
            )
            .width(340)
            .padding(17)
            .style(appearance::dialog)
            .into(),
        )
    }
}
