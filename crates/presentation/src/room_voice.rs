//! Controls for the room's local voice session.

use campfire_application::room::{VoiceChannel, VoiceRequest, VoiceState};
use iced::{
    Element,
    widget::{button, checkbox, row, text},
};

#[derive(Clone, Copy)]
pub struct VoiceCopy {
    pub voice: &'static str,
    pub channels: [&'static str; 3],
    pub leave: &'static str,
    pub microphone: &'static str,
    pub sound: &'static str,
}

pub(crate) fn controls(
    state: VoiceState,
    available: bool,
    copy: VoiceCopy,
) -> Element<'static, VoiceRequest> {
    let mut controls = row![text(copy.voice)]
        .spacing(8)
        .align_y(iced::Alignment::Center);
    for (channel, label) in VoiceChannel::ALL.into_iter().zip(copy.channels) {
        controls = controls.push(
            button(label)
                .style(if state.channel == Some(channel) {
                    button::primary
                } else {
                    button::secondary
                })
                .on_press_maybe(
                    (available && state.channel != Some(channel))
                        .then_some(VoiceRequest::Join(channel)),
                ),
        );
    }
    if state.channel.is_some() {
        controls = controls
            .push(
                checkbox(!state.muted)
                    .label(copy.microphone)
                    .on_toggle_maybe(
                        available.then_some(|enabled: bool| VoiceRequest::SetMuted(!enabled)),
                    ),
            )
            .push(checkbox(!state.deafened).label(copy.sound).on_toggle_maybe(
                available.then_some(|enabled: bool| VoiceRequest::SetDeafened(!enabled)),
            ))
            .push(button(copy.leave).on_press_maybe(available.then_some(VoiceRequest::Leave)));
    }
    controls.wrap().into()
}
