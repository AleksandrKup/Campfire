use super::appearance;
use campfire_application::{
    contacts::RoomParticipant,
    room::RoomWorkspace,
    session::SessionId,
    voice::{MAX_PEER_GAIN_PERCENT, PeerGain, PeerGainError},
};
use iced::{
    Alignment, Element, Length,
    widget::{button, column, container, progress_bar, row, slider, text, tooltip},
};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

const SAVE_DELAY: Duration = Duration::from_millis(150);

#[derive(Clone, Copy)]
pub struct ParticipantVoiceCopy {
    pub gain: &'static str,
    pub speaking: &'static str,
    pub muted: &'static str,
    pub deafened: &'static str,
    pub failure: &'static str,
}

#[derive(Clone, Debug)]
pub(super) enum Message {
    Edit(String, u16),
    Save(String),
    Reset(String),
}

#[derive(Default)]
pub(super) struct Panel {
    editors: BTreeMap<String, Editor>,
    pending: Option<PeerGain>,
}

struct Editor {
    percent: u16,
    save_at: Option<Instant>,
    failed: bool,
}

impl Panel {
    pub(super) fn close(&mut self) {
        self.editors.clear();
        self.pending = None;
    }

    pub(super) fn needs_poll(&self) -> bool {
        self.pending.is_none() && self.editors.values().any(|editor| editor.save_at.is_some())
    }

    pub(super) fn update(
        &mut self,
        message: Message,
        session: Option<SessionId>,
        workspace: &mut (impl RoomWorkspace + campfire_application::contacts::Workspace),
    ) {
        self.change(message, Instant::now());
        self.poll(session, workspace);
    }

    fn change(&mut self, message: Message, now: Instant) {
        match message {
            Message::Edit(peer, percent) => {
                self.edit(peer, percent, now + SAVE_DELAY);
            }
            Message::Reset(peer) => {
                self.edit(peer, 100, now);
            }
            Message::Save(peer) => {
                if let Some(editor) = self.editors.get_mut(&peer) {
                    editor.save_at = Some(now);
                    editor.failed = false;
                }
            }
        }
    }

    fn edit(&mut self, peer: String, percent: u16, save_at: Instant) {
        self.editors.insert(
            peer,
            Editor {
                percent: percent.min(MAX_PEER_GAIN_PERCENT),
                save_at: Some(save_at),
                failed: false,
            },
        );
    }

    pub(super) fn poll(
        &mut self,
        session: Option<SessionId>,
        workspace: &mut (impl RoomWorkspace + campfire_application::contacts::Workspace),
    ) {
        if let Some(gain) = self.next_gain(Instant::now()) {
            let result = match session {
                Some(session) => workspace.set_peer_voice_gain(session, gain),
                None => workspace.try_contact_request(
                    campfire_application::contacts::Request::SetVoiceGain(gain),
                ),
            };
            if result.is_err() {
                self.fail_pending();
            }
        }
    }

    fn next_gain(&mut self, now: Instant) -> Option<PeerGain> {
        if self.pending.is_some() {
            return None;
        }
        let peer = self
            .editors
            .iter()
            .filter_map(|(peer, editor)| editor.save_at.map(|time| (peer, time)))
            .filter(|(_, time)| *time <= now)
            .min_by_key(|(_, time)| *time)?
            .0
            .clone();
        let editor = self.editors.get_mut(&peer)?;
        editor.save_at = None;
        editor.failed = false;
        let gain = PeerGain {
            peer,
            percent: editor.percent,
        };
        self.pending = Some(gain.clone());
        Some(gain)
    }

    fn fail_pending(&mut self) {
        if let Some(pending) = self.pending.take()
            && let Some(editor) = self.editors.get_mut(&pending.peer)
        {
            editor.failed = true;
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
                if self.pending.as_ref() == Some(&gain) {
                    self.pending = None;
                    if self
                        .editors
                        .get(&gain.peer)
                        .is_some_and(|editor| editor.percent == gain.percent)
                    {
                        self.editors.remove(&gain.peer);
                    }
                }
            }
            Err(_) => self.fail_pending(),
        }
    }

    pub(super) fn controls<'a>(
        &'a self,
        member: &'a RoomParticipant,
        copy: ParticipantVoiceCopy,
        enabled: bool,
    ) -> Element<'a, Message> {
        self.controls_for(
            &member.id,
            member.voice_activity.gain_percent,
            copy,
            enabled,
        )
    }

    pub(super) fn controls_for<'a>(
        &'a self,
        peer: &'a str,
        saved_percent: u16,
        copy: ParticipantVoiceCopy,
        enabled: bool,
    ) -> Element<'a, Message> {
        let editor = self.editors.get(peer);
        let percent = editor.map_or(saved_percent, |editor| editor.percent);
        let level: Element<'_, Message> = if enabled {
            slider(0..=MAX_PEER_GAIN_PERCENT, percent, move |value| {
                Message::Edit(peer.to_owned(), value)
            })
            .height(18)
            .width(Length::Fill)
            .style(appearance::fields::slider)
            .on_release(Message::Save(peer.to_owned()))
            .into()
        } else {
            container(
                progress_bar(0.0..=f32::from(MAX_PEER_GAIN_PERCENT), f32::from(percent)).girth(4),
            )
            .center_y(18)
            .width(Length::Fill)
            .into()
        };
        let controls = row![
            tooltip(
                appearance::icon(
                    if percent == 0 {
                        appearance::Icon::SpeakerMuted
                    } else {
                        appearance::Icon::Speaker
                    },
                    15.0,
                    appearance::MUTED,
                ),
                text(copy.gain).size(12),
                tooltip::Position::Top,
            ),
            level,
            tooltip(
                button(text(format!("{percent}%")).size(11))
                    .width(43)
                    .padding([2, 0])
                    .style(appearance::link)
                    .on_press_maybe(enabled.then(|| Message::Reset(peer.to_owned()))),
                text(crate::localization::tr!(voice_reset_volume)).size(12),
                tooltip::Position::Top,
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        let mut content = column![controls].spacing(3);
        if editor.is_some_and(|editor| editor.failed) {
            content = content.push(text(copy.failure).size(11).color(appearance::DANGER));
        }
        content.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_without_mouse_release_are_coalesced_and_saved_after_the_delay() {
        let now = Instant::now();
        let mut panel = Panel::default();
        panel.change(Message::Edit("friend".into(), 110), now);
        panel.change(
            Message::Edit("friend".into(), 150),
            now + Duration::from_millis(50),
        );
        assert!(panel.needs_poll());
        assert!(panel.next_gain(now + SAVE_DELAY).is_none());
        let gain = panel
            .next_gain(now + Duration::from_millis(200))
            .expect("debounced update");
        assert_eq!(gain.percent, 150);
        assert!(
            !panel.needs_poll(),
            "an acknowledgement wakes the UI while pending"
        );
        panel.apply(&mut [], Ok(gain));
        assert!(panel.editors.is_empty());
        assert!(!panel.needs_poll());
    }

    #[test]
    fn delayed_acknowledgement_preserves_newer_edits_for_each_friend() {
        let now = Instant::now();
        let mut panel = Panel::default();
        panel.change(Message::Edit("first".into(), 120), now);
        panel.change(Message::Save("first".into()), now);
        let initial = panel.next_gain(now).expect("first update");
        panel.change(Message::Edit("first".into(), 180), now);
        panel.change(
            Message::Edit("second".into(), 60),
            now + Duration::from_millis(1),
        );
        assert!(panel.next_gain(now + SAVE_DELAY * 2).is_none());

        panel.apply(&mut [], Ok(initial));
        assert_eq!(panel.editors["first"].percent, 180);
        let updated = panel
            .next_gain(now + SAVE_DELAY * 2)
            .expect("latest first-friend update");
        assert_eq!(updated.peer, "first");
        assert_eq!(updated.percent, 180);
        panel.apply(&mut [], Ok(updated));
        let second = panel
            .next_gain(now + SAVE_DELAY * 2)
            .expect("second-friend update");
        assert_eq!(second.peer, "second");
        assert_eq!(second.percent, 60);
        panel.apply(&mut [], Ok(second));
        assert!(panel.editors.is_empty());
        assert!(!panel.needs_poll());
    }

    #[test]
    fn failed_updates_remain_retryable_and_do_not_discard_newer_edits() {
        let now = Instant::now();
        let mut panel = Panel::default();
        panel.change(Message::Reset("friend".into()), now);
        let _ = panel.next_gain(now).expect("reset is immediate");
        panel.apply(&mut [], Err(PeerGainError::Save));
        assert!(panel.editors["friend"].failed);
        assert!(
            !panel.needs_poll(),
            "a failure must not trigger an endless retry"
        );

        panel.change(Message::Save("friend".into()), now);
        let _ = panel.next_gain(now).expect("explicit retry");
        panel.change(Message::Edit("friend".into(), 175), now);
        panel.apply(&mut [], Err(PeerGainError::Save));
        assert!(panel.needs_poll());
        let latest = panel
            .next_gain(now + SAVE_DELAY)
            .expect("newer edit survives failure");
        assert_eq!(latest.percent, 175);
        panel.close();
        assert!(panel.pending.is_none());
        assert!(panel.editors.is_empty());
        assert!(!panel.needs_poll());
    }
}
