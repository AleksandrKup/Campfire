//! Both devices require an explicit confirmation for the current channel.
//! Invitations are never rendered in clear text or included in Debug output.
use super::appearance;
use crate::localization::tr;
use campfire_application::profile::{
    backup::Workspace,
    handoff::{Event, Failure, Invitation, Request, Role},
};
use iced::{
    Element, Length, Task, clipboard,
    widget::{button, checkbox, column, container, row, rule, text, text_input},
};

#[derive(Clone, Debug)]
pub(crate) enum Message {
    Offer,
    Receive,
    Edit(Invitation),
    Connect,
    Copy,
    Microphone(bool),
    Confirm(u64),
    Recovery,
    Recover,
    Cancel,
}

#[derive(Default)]
enum Step {
    #[default]
    Home,
    Connecting,
    Invitation {
        code: Invitation,
        copied: bool,
    },
    Enter(Invitation),
    Compare {
        transaction: u64,
        code: String,
        role: Role,
        microphone: bool,
    },
    Waiting,
    Moving,
    Recovery,
    Failed(Failure),
}

#[derive(Default)]
pub(super) struct Panel {
    pub(super) away: bool,
    step: Step,
}

impl Panel {
    pub(super) fn pending(&self) -> bool {
        matches!(
            self.step,
            Step::Connecting
                | Step::Invitation { .. }
                | Step::Compare { .. }
                | Step::Waiting
                | Step::Moving
        )
    }
    pub(super) fn moving(&self) -> bool {
        matches!(self.step, Step::Moving)
    }

    pub(super) fn close(&mut self, workspace: &mut impl Workspace) {
        if self.pending() {
            if self.moving() {
                return;
            }
            let _ = workspace.request_handoff(Request::Cancel);
        }
        self.step = Step::Home;
    }

    pub(super) fn poll(&mut self, workspace: &mut impl Workspace) -> bool {
        match workspace.poll_handoff() {
            Some(Event::Restart) => return true,
            Some(event) if self.pending() => {
                self.step = match event {
                    Event::Offered(code) => Step::Invitation {
                        code,
                        copied: false,
                    },
                    Event::Compare {
                        transaction,
                        code,
                        role,
                    } => Step::Compare {
                        transaction,
                        code,
                        role,
                        microphone: false,
                    },
                    Event::Transferring => Step::Moving,
                    Event::Failed(error) => Step::Failed(error),
                    Event::Restart => return true,
                }
            }
            _ => {}
        }
        false
    }

    pub(super) fn update(
        &mut self,
        workspace: &mut impl Workspace,
        message: Message,
    ) -> Task<Message> {
        let (request, step) = match (&mut self.step, message) {
            (Step::Home, Message::Offer) if !self.away => (Request::Offer, Step::Connecting),
            (Step::Home, Message::Receive) => {
                self.step = Step::Enter(Invitation::default());
                return Task::none();
            }
            (Step::Enter(input), Message::Edit(value)) => {
                if value.expose().len() <= 4096 {
                    *input = value
                } else {
                    *input = Invitation::default()
                }
                return Task::none();
            }
            (Step::Enter(input), Message::Connect) if !input.expose().trim().is_empty() => {
                (Request::Connect(std::mem::take(input)), Step::Connecting)
            }
            (Step::Invitation { code, copied }, Message::Copy) => {
                *copied = true;
                return clipboard::write(code.expose().to_owned());
            }
            (
                Step::Compare {
                    role: Role::Receive,
                    microphone,
                    ..
                },
                Message::Microphone(enabled),
            ) => {
                *microphone = enabled;
                return Task::none();
            }
            (
                Step::Compare {
                    transaction,
                    microphone,
                    ..
                },
                Message::Confirm(expected),
            ) if expected == *transaction => (
                Request::Confirm {
                    transaction: *transaction,
                    allow_microphone: *microphone,
                },
                Step::Waiting,
            ),
            (Step::Home, Message::Recovery) if self.away => {
                self.step = Step::Recovery;
                return Task::none();
            }
            (Step::Recovery, Message::Recover) if self.away => (Request::RecoverHere, Step::Moving),
            (_, Message::Cancel) => {
                self.close(workspace);
                return Task::none();
            }
            _ => return Task::none(),
        };
        self.step = if workspace.request_handoff(request).is_ok() {
            step
        } else {
            Step::Failed(Failure::Busy)
        };
        Task::none()
    }

    pub(super) fn view(&self) -> Element<'_, Message> {
        let back = || {
            button(tr!(cancel))
                .style(appearance::quiet)
                .padding([8, 14])
                .on_press(Message::Cancel)
        };
        let mut content = column![].spacing(14).width(Length::Fill);
        let description = |label: &'static str| text(label).size(14).color(appearance::MUTED);
        let title = |label: &'static str| text(label).size(20);
        match &self.step {
            Step::Home if self.away => {
                content = content
                    .push(title(tr!(device_away_title)))
                    .push(description(tr!(device_away_tip)))
                    .push(
                        button(tr!(device_receive))
                            .style(appearance::accent)
                            .padding([9, 16])
                            .on_press(Message::Receive),
                    )
                    .push(rule::horizontal(1).style(appearance::rule_style))
                    .push(
                        button(text(tr!(device_fallback)).size(14))
                            .style(appearance::quiet)
                            .on_press(Message::Recovery),
                    );
            }
            Step::Home => {
                content = content
                    .push(title(tr!(device_move_title)))
                    .push(description(tr!(device_move_explainer)))
                    .push(
                        row![
                            button(tr!(device_offer))
                                .style(appearance::accent)
                                .padding([9, 16])
                                .on_press(Message::Offer),
                            button(tr!(device_receive))
                                .style(appearance::quiet)
                                .padding([9, 16])
                                .on_press(Message::Receive),
                        ]
                        .spacing(10),
                    )
                    .push(rule::horizontal(1).style(appearance::rule_style))
                    .push(description(tr!(device_local_only)));
            }
            Step::Invitation { copied, .. } => {
                content = content
                    .push(title(tr!(device_offer_title)))
                    .push(description(tr!(device_offer_tip)))
                    .push(text(tr!(device_sensitive)).size(14))
                    .push(
                        row![
                            button(if *copied {
                                tr!(device_copied)
                            } else {
                                tr!(device_copy)
                            })
                            .style(appearance::accent)
                            .padding([8, 14])
                            .on_press(Message::Copy),
                            back(),
                        ]
                        .spacing(10),
                    );
            }
            Step::Enter(input) => {
                content = content
                    .push(title(tr!(device_paste_title)))
                    .push(description(tr!(device_paste_tip)))
                    .push(
                        text_input(tr!(device_paste_placeholder), input.expose())
                            .secure(true)
                            .style(appearance::fields::text_input)
                            .padding(10)
                            .on_input(|value| Message::Edit(Invitation::from_input(value)))
                            .on_submit(Message::Connect),
                    )
                    .push(
                        row![
                            button(tr!(device_connect))
                                .style(appearance::accent)
                                .padding([8, 14])
                                .on_press_maybe(
                                    (!input.expose().trim().is_empty()).then_some(Message::Connect)
                                ),
                            back(),
                        ]
                        .spacing(10),
                    );
            }
            Step::Compare {
                transaction,
                code,
                role,
                microphone,
            } => {
                content = content
                    .push(title(tr!(device_check_code)))
                    .push(
                        container(text(code.as_str()).size(36).font(iced::Font::MONOSPACE))
                            .style(appearance::composer_well)
                            .padding([10, 22]),
                    )
                    .push(description(match role {
                        Role::Send => tr!(device_send_warning),
                        Role::Receive => tr!(device_receive_warning),
                    }));
                if *role == Role::Receive {
                    content = content.push(
                        checkbox(*microphone)
                            .label(tr!(device_mic))
                            .text_size(14)
                            .style(appearance::fields::checkbox)
                            .on_toggle(Message::Microphone),
                    );
                }
                content = content.push(
                    row![
                        button(tr!(device_confirm))
                            .style(appearance::accent)
                            .padding([8, 14])
                            .on_press(Message::Confirm(*transaction)),
                        back(),
                    ]
                    .spacing(10),
                );
            }
            Step::Recovery => {
                content = content
                    .push(title(tr!(device_recover_title)))
                    .push(description(tr!(device_recover_warning)))
                    .push(
                        row![
                            button(tr!(device_recover))
                                .padding([8, 14])
                                .style(appearance::danger_button)
                                .on_press(Message::Recover),
                            back(),
                        ]
                        .spacing(10),
                    )
            }
            Step::Connecting => content = content.push(title(tr!(connecting))).push(back()),
            Step::Waiting => content = content.push(description(tr!(device_pending))).push(back()),
            Step::Moving => content = content.push(description(tr!(device_moving))),
            Step::Failed(error) => {
                content = content
                    .push(title(tr!(device_move_title)))
                    .push(text(failure(*error)).size(15).color(appearance::DANGER))
                    .push(
                        button(tr!(device_back))
                            .style(appearance::quiet)
                            .on_press(Message::Cancel),
                    );
            }
        }
        container(content).max_width(570).width(Length::Fill).into()
    }
}

fn failure(error: Failure) -> &'static str {
    match error {
        Failure::InvalidInvitation => tr!(device_invalid),
        Failure::Expired => tr!(device_expired),
        Failure::Unreachable => tr!(device_unreachable),
        Failure::SameDevice => tr!(device_same),
        Failure::Cancelled => tr!(device_cancelled),
        Failure::Busy => tr!(device_busy),
        Failure::DifferentProfile => tr!(device_different),
        Failure::NotReady => tr!(device_not_ready),
        Failure::Storage => tr!(device_storage),
        Failure::InvalidProfile => tr!(device_invalid_profile),
        Failure::Interrupted => tr!(device_interrupted),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use campfire_application::{profile::backup, session::QueueUnavailable};
    #[derive(Default)]
    struct Fake {
        events: Option<Event>,
        requests: Vec<Request>,
    }
    impl Workspace for Fake {
        fn request_handoff(&mut self, request: Request) -> Result<(), QueueUnavailable> {
            self.requests.push(request);
            Ok(())
        }
        fn poll_handoff(&mut self) -> Option<Event> {
            self.events.take()
        }
        fn request_backup(&mut self, _request: backup::Request) -> Result<(), QueueUnavailable> {
            unreachable!()
        }
        fn poll_backup(&mut self) -> Option<Result<backup::Event, backup::Error>> {
            None
        }
        fn clear_backup_preview(&mut self) {}
    }

    #[test]
    fn device_handoff_requires_a_fresh_code_and_explicit_microphone_choice() {
        let mut panel = Panel::default();
        let mut fake = Fake::default();
        let _ = panel.update(&mut fake, Message::Receive);
        let _ = panel.update(
            &mut fake,
            Message::Edit(Invitation::from_input("private fixture".into())),
        );
        let _ = panel.update(&mut fake, Message::Connect);
        assert!(matches!(fake.requests.pop(), Some(Request::Connect(_))));
        for (ticket, mic) in [(7, false), (8, true)] {
            fake.events = Some(Event::Compare {
                transaction: ticket,
                code: "123 456".into(),
                role: Role::Receive,
            });
            assert!(!panel.poll(&mut fake));
            let _ = panel.update(&mut fake, Message::Confirm(ticket - 1));
            assert!(fake.requests.is_empty());
            if mic {
                let _ = panel.update(&mut fake, Message::Microphone(true));
            }
            let _ = panel.update(&mut fake, Message::Confirm(ticket));
            assert!(
                matches!(fake.requests.pop(),Some(Request::Confirm{transaction,allow_microphone})
                if transaction==ticket && allow_microphone==mic)
            );
        }
        fake.events = Some(Event::Transferring);
        assert!(!panel.poll(&mut fake));
        panel.close(&mut fake);
        assert!(panel.moving() && fake.requests.is_empty());
        fake.events = Some(Event::Restart);
        assert!(panel.poll(&mut fake));
    }

    #[test]
    fn device_handoff_closing_the_panel_cancels_the_invitation_and_recovery_needs_confirmation() {
        let mut panel = Panel::default();
        let mut fake = Fake::default();
        let _ = panel.update(&mut fake, Message::Offer);
        assert!(matches!(fake.requests.pop(), Some(Request::Offer)));
        fake.events = Some(Event::Offered(Invitation::from_input(
            "private fixture".into(),
        )));
        assert!(!panel.poll(&mut fake));
        panel.close(&mut fake);
        assert!(matches!(fake.requests.pop(), Some(Request::Cancel)));
        panel.away = true;
        let _ = panel.update(&mut fake, Message::Offer);
        let _ = panel.update(&mut fake, Message::Recover);
        assert!(fake.requests.is_empty());
        let _ = panel.update(&mut fake, Message::Recovery);
        assert!(fake.requests.is_empty());
        let _ = panel.update(&mut fake, Message::Recover);
        assert!(matches!(fake.requests.pop(), Some(Request::RecoverHere)));
    }
}
