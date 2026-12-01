//! Confirm changes to history retention and display the cleanup worker's progress.

use super::super::appearance;
use campfire_application::history::retention::{
    Error, Event, Request, RetentionPeriod, Status, Summary, Workspace,
};
use iced::{
    Element, Length,
    widget::{button, column, container, row, text},
};

#[derive(Clone, Copy)]
pub struct RetentionCopy {
    pub title: &'static str,
    pub description: &'static str,
    pub waiting: &'static str,
    pub unavailable: &'static str,
    pub periods: [&'static str; 5],
    pub schedule: &'static str,
    pub running: &'static str,
    pub clean_now: &'static str,
    pub confirm_enable: &'static str,
    pub cancel: &'static str,
    pub retry: &'static str,
    pub confirmation: fn(&str) -> String,
    pub finished: fn(Summary) -> String,
    pub error: fn(Error) -> &'static str,
}

impl RetentionCopy {
    fn period(self, period: RetentionPeriod) -> &'static str {
        match period {
            RetentionPeriod::Forever => self.periods[0],
            RetentionPeriod::SevenDays => self.periods[1],
            RetentionPeriod::ThirtyDays => self.periods[2],
            RetentionPeriod::NinetyDays => self.periods[3],
            RetentionPeriod::OneYear => self.periods[4],
        }
    }
}

#[derive(Clone, Debug)]
pub(in crate::main_window) enum Message {
    Select(RetentionPeriod),
    PrepareRun,
    Confirm,
    Cancel,
}

#[derive(Default)]
pub(super) struct Panel {
    status: Option<Status>,
    confirmation: Option<Request>,
    pending: bool,
    summary: Option<Summary>,
    error: Option<Error>,
}

impl Panel {
    pub(super) fn apply(&mut self, event: Event) {
        match event {
            Event::Status(status) => self.status = Some(status),
            Event::Requested(result) => {
                self.pending = false;
                self.error = result.err();
            }
            Event::Finished(summary) => self.summary = Some(summary),
            Event::Failed(error) => self.error = Some(error),
            Event::ArchiveChanged { .. } => {}
        }
    }

    pub(super) fn is_saving(&self) -> bool {
        self.pending
    }

    pub(super) fn dismiss_confirmation(&mut self) {
        self.confirmation = None;
    }

    pub(super) fn update(&mut self, workspace: &mut impl Workspace, message: Message) {
        let Some(status) = self
            .status
            .filter(|status| status.available && !self.pending)
        else {
            return;
        };
        match message {
            Message::Select(period) => {
                self.confirmation = None;
                if period != status.period {
                    let request = Request::SetPeriod(period);
                    if period == RetentionPeriod::Forever {
                        self.submit(workspace, request);
                    } else {
                        self.confirmation = Some(request);
                    }
                }
            }
            Message::PrepareRun
                if status.period != RetentionPeriod::Forever && !status.cleaning =>
            {
                self.confirmation = Some(Request::RunNow);
            }
            Message::Confirm => {
                if let Some(request) = self.confirmation.take() {
                    self.submit(workspace, request);
                }
            }
            Message::Cancel => self.dismiss_confirmation(),
            _ => {}
        }
    }

    fn submit(&mut self, workspace: &mut impl Workspace, request: Request) {
        self.error = None;
        self.summary = None;
        match workspace.submit_retention(request) {
            Ok(()) => self.pending = true,
            Err(error) => self.error = Some(Error::Queue(error)),
        }
    }

    pub(super) fn view(&self, copy: RetentionCopy) -> Element<'_, Message> {
        let content = column![
            text(copy.title).size(20),
            text(copy.description).size(13).color(appearance::MUTED),
        ]
        .spacing(8)
        .width(Length::Fill);
        let Some(status) = self.status else {
            return content
                .push(text(copy.waiting).color(appearance::MUTED))
                .into();
        };
        if !status.available {
            return content
                .push(text(copy.unavailable).color(appearance::DANGER))
                .into();
        }
        let selected = match self.confirmation {
            Some(Request::SetPeriod(period)) => period,
            _ => status.period,
        };
        let options =
            RetentionPeriod::ALL
                .into_iter()
                .fold(row![].spacing(6), |options, period| {
                    options.push(
                        button(text(copy.period(period)).size(14))
                            .padding([7, 9])
                            .style(if selected == period {
                                appearance::selected
                            } else {
                                appearance::muted
                            })
                            .on_press_maybe(
                                (!self.pending
                                    && (self.confirmation.is_some() || status.period != period))
                                    .then_some(Message::Select(period)),
                            ),
                    )
                });
        let mut content = content.push(options.wrap());
        if let Some(request) = self.confirmation {
            content = content.push(confirm(copy, request, selected));
        } else if status.period != RetentionPeriod::Forever {
            content = content.push(text(copy.schedule).size(13).color(appearance::MUTED));
            content = if status.cleaning {
                content.push(text(copy.running).color(appearance::MUTED))
            } else {
                content.push(
                    button(copy.clean_now)
                        .style(appearance::quiet)
                        .on_press_maybe((!self.pending).then_some(Message::PrepareRun)),
                )
            };
        }
        if status.retrying {
            content = content.push(text(copy.retry).size(13).color(appearance::MUTED));
        }
        if let Some(summary) = self.summary {
            content = content.push(text((copy.finished)(summary)));
        }
        if let Some(error) = self.error {
            content = content.push(text((copy.error)(error)).color(appearance::DANGER));
        }
        content.into()
    }
}

fn confirm(
    copy: RetentionCopy,
    request: Request,
    period: RetentionPeriod,
) -> Element<'static, Message> {
    let action = match request {
        Request::SetPeriod(_) => copy.confirm_enable,
        Request::RunNow => copy.clean_now,
    };
    container(
        column![
            text((copy.confirmation)(copy.period(period))).color(appearance::DANGER),
            row![
                button(copy.cancel)
                    .style(appearance::quiet)
                    .on_press(Message::Cancel),
                button(action)
                    .style(appearance::danger)
                    .on_press(Message::Confirm),
            ]
            .spacing(8)
            .width(Length::Fill)
            .wrap()
            .align_x(iced::Alignment::End),
        ]
        .spacing(10),
    )
    .width(Length::Fill)
    .padding(12)
    .style(|theme| appearance::card(theme, 10.0))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use campfire_application::session::QueueUnavailable;

    #[derive(Default)]
    struct Requests(Vec<Request>);

    impl Workspace for Requests {
        fn submit_retention(&mut self, request: Request) -> Result<(), QueueUnavailable> {
            self.0.push(request);
            Ok(())
        }
    }

    #[test]
    fn destructive_settings_require_a_confirmation_for_each_operation() {
        let mut requests = Requests::default();
        let mut panel = Panel::default();
        let mut status = Status {
            period: RetentionPeriod::Forever,
            available: true,
            cleaning: false,
            retrying: false,
        };
        panel.apply(Event::Status(status));
        panel.update(&mut requests, Message::Select(RetentionPeriod::SevenDays));
        assert!(requests.0.is_empty());
        panel.dismiss_confirmation();
        panel.update(&mut requests, Message::Confirm);
        assert!(requests.0.is_empty());

        panel.update(&mut requests, Message::Select(RetentionPeriod::SevenDays));
        panel.update(&mut requests, Message::Confirm);
        status.period = RetentionPeriod::SevenDays;
        panel.apply(Event::Status(status));
        panel.apply(Event::Requested(Ok(())));
        assert_eq!(requests.0, [Request::SetPeriod(RetentionPeriod::SevenDays)]);

        panel.update(&mut requests, Message::PrepareRun);
        assert_eq!(requests.0.len(), 1);
        panel.update(&mut requests, Message::Confirm);
        assert_eq!(requests.0.last(), Some(&Request::RunNow));
    }
}
