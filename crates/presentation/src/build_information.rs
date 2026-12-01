//! Build information panel within the Iced desktop window.

use crate::main_window::appearance::{self, fields};
use campfire_application::build_information::{
    BuildInformation, BuildPackage, ExportError, Report, ReportExporter,
};
use iced::{
    Element, Length, Task,
    widget::{button, column, container, row, scrollable, space, text},
};
use std::path::PathBuf;

const PACKAGES_PER_PAGE: usize = 16;

#[derive(Clone, Copy)]
pub struct BuildInformationCopy {
    pub title: &'static str,
    pub commit: fn(&str) -> String,
    pub modified_checkout: &'static str,
    pub unknown_checkout: &'static str,
    pub unknown: &'static str,
    pub platform: fn(&str, &str) -> String,
    pub dependencies: &'static str,
    pub inventory_scope: &'static str,
    pub previous: &'static str,
    pub next: &'static str,
    pub save: &'static str,
    pub saved: &'static str,
    pub save_failed: &'static str,
    pub close: &'static str,
}

pub(crate) struct Page {
    information: fn() -> &'static BuildInformation,
    copy: BuildInformationCopy,
    package_page: Option<usize>,
    export: ExportState,
}

enum ExportState {
    Idle,
    Saving,
    Saved(PathBuf),
    Failed,
}

#[derive(Clone, Debug)]
pub(crate) enum Message {
    ToggleDependencies,
    PreviousPage,
    NextPage,
    Export,
    Exported(Result<PathBuf, ExportError>),
    Close,
}

impl Page {
    pub(crate) fn new(
        information: fn() -> &'static BuildInformation,
        copy: BuildInformationCopy,
    ) -> Self {
        Self {
            information,
            copy,
            package_page: None,
            export: ExportState::Idle,
        }
    }

    pub(crate) fn set_copy(&mut self, copy: BuildInformationCopy) {
        self.copy = copy;
    }

    pub(crate) fn is_saving(&self) -> bool {
        matches!(self.export, ExportState::Saving)
    }

    pub(crate) fn update(
        &mut self,
        exporter: &impl ReportExporter,
        message: Message,
    ) -> Task<Message> {
        match message {
            Message::ToggleDependencies => {
                self.package_page = self.package_page.is_none().then_some(0);
            }
            Message::PreviousPage => {
                self.package_page = self.package_page.map(|page| page.saturating_sub(1));
            }
            Message::NextPage => {
                let last_page = self.page_count().saturating_sub(1);
                self.package_page = self.package_page.map(|page| (page + 1).min(last_page));
            }
            Message::Export if !self.is_saving() => {
                self.export = ExportState::Saving;
                return Task::perform(exporter.export(Report::BuildInformation), Message::Exported);
            }
            Message::Exported(result) if self.is_saving() => {
                self.export = match result {
                    Ok(path) => ExportState::Saved(path),
                    Err(_) => ExportState::Failed,
                };
            }
            _ => {}
        }
        Task::none()
    }

    pub(crate) fn view(&self) -> Element<'_, Message> {
        let copy = self.copy;
        let information = (self.information)();
        let revision = information.revision.as_deref().unwrap_or(copy.unknown);
        let mut content = column![
            row![
                text(copy.title).size(24),
                space::horizontal(),
                button(copy.close)
                    .style(appearance::quiet)
                    .on_press(Message::Close),
            ]
            .align_y(iced::Alignment::Center),
            text(format!("Campfire {}", information.version)).size(20),
            text((copy.commit)(revision)),
            text(&information.compiler),
            text((copy.platform)(&information.target, &information.profile)),
        ]
        .spacing(10);
        let checkout_note = match information.modified_checkout {
            Some(true) => Some(copy.modified_checkout),
            None => Some(copy.unknown_checkout),
            Some(false) => None,
        };
        if let Some(note) = checkout_note {
            content = content.push(text(note));
        }
        content = content.push(
            row![
                button(copy.dependencies)
                    .style(appearance::quiet)
                    .on_press(Message::ToggleDependencies),
                button(copy.save)
                    .style(appearance::accent)
                    .on_press_maybe((!self.is_saving()).then_some(Message::Export)),
            ]
            .spacing(8),
        );
        match &self.export {
            ExportState::Saved(path) => {
                content = content
                    .push(text(copy.saved))
                    .push(text(path.to_string_lossy()));
            }
            ExportState::Failed => {
                content = content.push(text(copy.save_failed).color(appearance::DANGER));
            }
            _ => {}
        }
        if let Some(page) = self.package_page {
            content = content.push(self.inventory(&information.packages, page));
        }
        container(content.width(Length::Fill))
            .padding(24)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn page_count(&self) -> usize {
        (self.information)()
            .packages
            .len()
            .div_ceil(PACKAGES_PER_PAGE)
    }

    fn inventory<'a>(&self, packages: &'a [BuildPackage], page: usize) -> Element<'a, Message> {
        let start = page * PACKAGES_PER_PAGE;
        let end = (start + PACKAGES_PER_PAGE).min(packages.len());
        let rows = packages[start..end].iter().fold(
            column![].spacing(4).padding([0, 8]),
            |rows, package| {
                rows.push(row![
                    text(&package.name).width(Length::Fill),
                    text(&package.version)
                ])
            },
        );
        let pages = packages.len().div_ceil(PACKAGES_PER_PAGE);
        column![
            text(self.copy.inventory_scope),
            row![
                button(self.copy.previous)
                    .style(appearance::quiet)
                    .on_press_maybe((page > 0).then_some(Message::PreviousPage)),
                text(format!("{} / {}", page + 1, pages.max(1))),
                button(self.copy.next)
                    .style(appearance::quiet)
                    .on_press_maybe((page + 1 < pages).then_some(Message::NextPage)),
            ]
            .spacing(8)
            .align_y(iced::Alignment::Center),
            scrollable(rows)
                .style(fields::scrollable)
                .height(Length::Fill),
        ]
        .spacing(8)
        .into()
    }
}
