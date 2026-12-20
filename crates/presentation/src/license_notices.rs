//! Read-only browser for the bundled license catalog.

use crate::main_window::appearance::{self, fields};
use campfire_application::{
    build_information::{ExportError, Report, ReportExporter},
    license_notices::{Catalog, Origin},
};
use iced::{
    Element, Font, Length, Task, clipboard,
    widget::{button, column, container, row, scrollable, text, text_input},
};
use std::path::PathBuf;

const PACKAGES_PER_PAGE: usize = 24;

#[derive(Clone, Copy)]
pub struct LicenseNoticesCopy {
    pub title: &'static str,
    pub search: &'static str,
    pub empty: &'static str,
    pub choose_package: &'static str,
    pub authors: &'static str,
    pub source_code: &'static str,
    pub packaged: &'static str,
    pub upstream: &'static str,
    pub reference: &'static str,
    pub previous: &'static str,
    pub next: &'static str,
    pub copy: &'static str,
    pub save: &'static str,
    pub saved: &'static str,
    pub save_failed: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Document {
    Authors,
    Source,
    Notice(usize),
    Reference(usize),
}

#[derive(Clone, Debug)]
pub(crate) enum Message {
    Search(String),
    Previous,
    Next,
    Select(usize),
    Document(Document),
    Copy,
    Save,
    Saved(Result<PathBuf, ExportError>),
}

#[derive(Default)]
enum Export {
    #[default]
    Idle,
    Saving,
    Saved(PathBuf),
    Failed,
}

pub(crate) struct Page {
    catalog: fn() -> &'static Catalog,
    copy: LicenseNoticesCopy,
    query: String,
    filtered: Option<Vec<usize>>,
    page: usize,
    package: Option<usize>,
    document: Option<Document>,
    export: Export,
}

impl Page {
    pub(crate) fn new(catalog: fn() -> &'static Catalog, copy: LicenseNoticesCopy) -> Self {
        Self {
            catalog,
            copy,
            query: String::new(),
            filtered: None,
            page: 0,
            package: None,
            document: None,
            export: Export::Idle,
        }
    }

    pub(crate) fn set_copy(&mut self, copy: LicenseNoticesCopy) {
        self.copy = copy;
    }

    pub(crate) fn is_saving(&self) -> bool {
        matches!(self.export, Export::Saving)
    }

    pub(crate) fn update(
        &mut self,
        message: Message,
        exporter: &impl ReportExporter,
    ) -> Task<Message> {
        let catalog = (self.catalog)();
        match message {
            Message::Search(query) => {
                let search = query.trim().to_lowercase();
                self.filtered = (!search.is_empty()).then(|| {
                    catalog
                        .packages
                        .iter()
                        .enumerate()
                        .filter_map(|(index, package)| {
                            (package.name.to_lowercase().contains(&search)
                                || package.license_expression.as_ref().is_some_and(|license| {
                                    license.to_lowercase().contains(&search)
                                }))
                            .then_some(index)
                        })
                        .collect()
                });
                self.query = query;
                self.page = 0;
                self.package = None;
                self.document = None;
            }
            Message::Previous => self.page = self.page.saturating_sub(1),
            Message::Next if self.page + 1 < self.page_count(catalog) => self.page += 1,
            Message::Select(index) => {
                if let Some(package) = catalog.packages.get(index) {
                    self.package = Some(index);
                    self.document = if !package.notices.is_empty() {
                        Some(Document::Notice(0))
                    } else {
                        (!package.reference_license_ids.is_empty())
                            .then_some(Document::Reference(0))
                    };
                }
            }
            Message::Document(document) => self.document = Some(document),
            Message::Copy => {
                if let Some((_, body)) = self.document(catalog) {
                    return clipboard::write(body.to_owned());
                }
            }
            Message::Save if !self.is_saving() => {
                self.export = Export::Saving;
                return Task::perform(exporter.export(Report::LicenseNotices), Message::Saved);
            }
            Message::Saved(result) if self.is_saving() => {
                self.export = result.map_or(Export::Failed, Export::Saved);
            }
            _ => {}
        }
        Task::none()
    }

    fn page_count(&self, catalog: &Catalog) -> usize {
        self.filtered
            .as_ref()
            .map_or(catalog.packages.len(), Vec::len)
            .div_ceil(PACKAGES_PER_PAGE)
            .max(1)
    }

    fn document<'a>(&self, catalog: &'a Catalog) -> Option<(Option<&'a str>, &'a str)> {
        let package = catalog.packages.get(self.package?)?;
        match self.document? {
            Document::Authors => Some((None, package.authors_url.as_deref()?)),
            Document::Source => Some((None, package.source_url.as_deref()?)),
            Document::Notice(index) => {
                let notice = package.notices.get(index)?;
                Some((notice.origin_url.as_deref(), catalog.text(notice)?))
            }
            Document::Reference(index) => {
                let license = catalog.reference(package.reference_license_ids.get(index)?)?;
                Some((Some(&license.origin_url), &license.text))
            }
        }
    }

    pub(crate) fn view(&self) -> Element<'_, Message> {
        let copy = self.copy;
        let catalog = (self.catalog)();
        let count = self
            .filtered
            .as_ref()
            .map_or(catalog.packages.len(), Vec::len);
        let start = self.page * PACKAGES_PER_PAGE;
        let mut packages = column![].spacing(3);
        if count == 0 {
            packages = packages.push(text(copy.empty));
        }
        for row in start..(start + PACKAGES_PER_PAGE).min(count) {
            let index = self.filtered.as_ref().map_or(row, |matches| matches[row]);
            let package = &catalog.packages[index];
            packages = packages.push(
                button(
                    text(format!("{} {}", package.name, package.version))
                        .size(13)
                        .wrapping(text::Wrapping::WordOrGlyph),
                )
                .width(Length::Fill)
                .style(if self.package == Some(index) {
                    appearance::selected_tab
                } else {
                    appearance::quiet
                })
                .on_press(Message::Select(index)),
            );
        }
        let pages = self.page_count(catalog);
        let list = column![
            text_input(copy.search, &self.query)
                .style(fields::text_input)
                .on_input(Message::Search),
            scrollable(packages)
                .style(fields::scrollable)
                .height(Length::Fill),
            row![
                button(copy.previous)
                    .style(appearance::quiet)
                    .on_press_maybe((self.page > 0).then_some(Message::Previous)),
                text(format!("{} / {pages}", self.page + 1)),
                button(copy.next)
                    .style(appearance::quiet)
                    .on_press_maybe((self.page + 1 < pages).then_some(Message::Next)),
            ]
            .spacing(6)
            .align_y(iced::Alignment::Center)
            .wrap(),
        ]
        .width(Length::FillPortion(2))
        .spacing(8);
        let mut content = column![
            text(copy.title).size(21),
            row![
                list,
                container(self.details(catalog)).width(Length::FillPortion(3))
            ]
            .spacing(12)
            .height(Length::Fill),
            button(copy.save)
                .style(appearance::accent)
                .on_press_maybe((!self.is_saving()).then_some(Message::Save)),
        ]
        .spacing(12);
        match &self.export {
            Export::Saved(path) => {
                content = content
                    .push(text(copy.saved))
                    .push(text(path.to_string_lossy()).wrapping(text::Wrapping::WordOrGlyph))
            }
            Export::Failed => {
                content = content.push(text(copy.save_failed).color(appearance::DANGER));
            }
            _ => {}
        }
        container(content)
            .padding(20)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn details<'a>(&self, catalog: &'a Catalog) -> Element<'a, Message> {
        let copy = self.copy;
        let Some(package) = self.package.and_then(|index| catalog.packages.get(index)) else {
            return text(copy.choose_package).into();
        };
        let mut details = column![
            text(format!("{} {}", package.name, package.version))
                .size(18)
                .wrapping(text::Wrapping::WordOrGlyph)
        ]
        .spacing(8);
        if let Some(license) = &package.license_expression {
            details = details.push(text(license));
        }
        if !package.declared_authors.is_empty() {
            details = details
                .push(text(copy.authors))
                .push(text(package.declared_authors.join(", ")));
        }
        let document_tab = |label: String, document| {
            button(text(label))
                .style(if self.document == Some(document) {
                    appearance::selected_tab
                } else {
                    appearance::quiet
                })
                .on_press(Message::Document(document))
        };
        let mut documents = row![].spacing(6);
        if package.authors_url.is_some() {
            documents = documents.push(document_tab(copy.authors.to_owned(), Document::Authors));
        }
        if package.source_url.is_some() {
            documents = documents.push(document_tab(copy.source_code.to_owned(), Document::Source));
        }
        for (index, notice) in package.notices.iter().enumerate() {
            let label = match notice.kind {
                Origin::Packaged => copy.packaged,
                Origin::Upstream => copy.upstream,
            };
            documents = documents.push(document_tab(
                format!("{label} · {}", notice.path),
                Document::Notice(index),
            ));
        }
        for (index, identifier) in package.reference_license_ids.iter().enumerate() {
            documents = documents.push(document_tab(
                format!("{} · {identifier}", copy.reference),
                Document::Reference(index),
            ));
        }
        details = details.push(documents.wrap());
        if let Some((origin, body)) = self.document(catalog) {
            if let Some(origin) = origin {
                details = details.push(text(origin).wrapping(text::Wrapping::WordOrGlyph));
            }
            details = details
                .push(
                    button(copy.copy)
                        .style(appearance::quiet)
                        .on_press(Message::Copy),
                )
                .push(
                    text(body)
                        .font(Font::MONOSPACE)
                        .size(14)
                        .wrapping(text::Wrapping::WordOrGlyph),
                );
        }
        scrollable(details)
            .style(fields::scrollable)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }
}
