use crate::localization::tr;
use crate::networking::room::ChatMessage;
pub(crate) mod all_rooms;
use crate::ui::controls::{self, Icon};
use crate::ui::theme::{control_surface_color, danger_color, muted_text_color};
use eframe::egui::{self, Color32, RichText};

const RESULTS_PER_PAGE: usize = 50;

#[derive(Clone, Copy, Default, PartialEq)]
enum FileFilter {
    #[default]
    All,
    WithFiles,
    WithoutFiles,
}
impl FileFilter {
    fn label(self) -> &'static str {
        match self {
            Self::All => tr!(all_messages),
            Self::WithFiles => tr!(with_files),
            Self::WithoutFiles => tr!(without_files),
        }
    }
}
#[derive(Clone, Default, PartialEq)]
struct Query {
    text: String,
    author: String,
    after: String,
    before: String,
    files: FileFilter,
}
impl Query {
    fn active_filters(&self) -> usize {
        usize::from(!self.author.trim().is_empty())
            + usize::from(!self.after.trim().is_empty() || !self.before.trim().is_empty())
            + usize::from(self.files != FileFilter::All)
    }

    fn predicate(&self, time_zone: jiff::tz::TimeZone) -> Result<SearchPredicate, String> {
        let parse_date = |text: &str| -> Result<Option<jiff::civil::Date>, String> {
            if text.trim().is_empty() {
                Ok(None)
            } else {
                text.trim()
                    .parse()
                    .map(Some)
                    .map_err(|_| tr!(enter_a_date_in_yyyy_mm_dd_format).into())
            }
        };
        let after = parse_date(&self.after)?;
        let before = parse_date(&self.before)?;
        if after
            .zip(before)
            .is_some_and(|(after, before)| after > before)
        {
            return Err(tr!(the_start_date_must_be_on_or_before_the).into());
        }
        Ok(SearchPredicate {
            terms: self
                .text
                .to_lowercase()
                .split_whitespace()
                .map(str::to_owned)
                .collect(),
            author: self.author.trim().to_lowercase(),
            after,
            before,
            files: self.files,
            time_zone,
        })
    }

    fn find(
        &self,
        messages: &[ChatMessage],
        time_zone: jiff::tz::TimeZone,
    ) -> Result<Vec<usize>, String> {
        let predicate = self.predicate(time_zone)?;
        Ok(messages
            .iter()
            .enumerate()
            .rev()
            .filter_map(|(index, message)| predicate.matches(message).then_some(index))
            .collect())
    }
}

struct SearchPredicate {
    terms: Vec<String>,
    author: String,
    after: Option<jiff::civil::Date>,
    before: Option<jiff::civil::Date>,
    files: FileFilter,
    time_zone: jiff::tz::TimeZone,
}

impl SearchPredicate {
    fn matches(&self, message: &ChatMessage) -> bool {
        if message.is_deleted() {
            return false;
        }
        if (self.files == FileFilter::WithFiles && !message.has_files())
            || (self.files == FileFilter::WithoutFiles && message.has_files())
        {
            return false;
        }
        if !self.author.is_empty()
            && !message.name.to_lowercase().contains(&self.author)
            && !message.author.to_lowercase().contains(&self.author)
        {
            return false;
        }
        if self.after.is_some() || self.before.is_some() {
            let Some(timestamp) = i64::try_from(message.timestamp)
                .ok()
                .and_then(|seconds| jiff::Timestamp::from_second(seconds).ok())
            else {
                return false;
            };
            let date = timestamp.to_zoned(self.time_zone.clone()).date();
            if self.after.is_some_and(|after| date < after)
                || self.before.is_some_and(|before| date > before)
            {
                return false;
            }
        }
        let attachment = message.file_names();
        let media = message.media.as_ref().map_or("", |media| media.name());
        let content = format!(
            "{}\n{}\n{}\n{}",
            message.text, message.name, attachment, media
        )
        .to_lowercase();
        self.terms.iter().all(|term| content.contains(term))
    }
}

#[derive(Default)]
pub struct ChatSearch {
    archive: all_rooms::AllRoomsSearch,
    open: bool,
    focus_query: bool,
    show_filters: bool,
    query: Query,
    cache: Option<SearchCacheKey>,
    matches: Vec<usize>,
    error: Option<String>,
    page: usize,
}
#[derive(PartialEq)]
struct SearchCacheKey {
    room_id: String,
    message_count: usize,
    query: Query,
}
impl ChatSearch {
    pub fn open(&mut self) {
        self.open = true;
        self.focus_query = true;
    }
    pub fn close(&mut self) {
        self.open = false;
        self.archive.close();
    }
    pub fn is_open(&self) -> bool {
        self.open
    }
    pub fn reset_room(&mut self) {
        *self = Self::default();
    }
    pub fn invalidate_messages(&mut self) {
        self.archive.invalidate();
        self.cache = None;
        self.matches.clear();
    }

    fn refresh(&mut self, room: &str, messages: &[ChatMessage]) {
        let key = SearchCacheKey {
            room_id: room.to_owned(),
            message_count: messages.len(),
            query: self.query.clone(),
        };
        if self.cache.as_ref() == Some(&key) {
            return;
        }
        if self
            .cache
            .as_ref()
            .is_none_or(|previous| previous.room_id != room || previous.query != self.query)
        {
            self.page = 0;
        }
        match self.query.find(messages, jiff::tz::TimeZone::system()) {
            Ok(matches) => {
                self.matches = matches;
                self.error = None;
            }
            Err(error) => {
                self.matches.clear();
                self.error = Some(error);
            }
        }
        self.page = self
            .page
            .min(self.matches.len().saturating_sub(1) / RESULTS_PER_PAGE);
        self.cache = Some(key);
    }

    pub fn show(
        &mut self,
        context: &egui::Context,
        room: Option<(&str, &str)>,
        messages: &[ChatMessage],
        history_directory: Option<&std::path::Path>,
    ) -> Option<(String, crate::chat::MessageKey)> {
        if !self.open {
            return None;
        }
        let Some((room_id, room_name)) = room else {
            self.close();
            return None;
        };
        if let Some(history_directory) = history_directory {
            if !self.archive.is_open() {
                self.archive.open_room(room_id, room_name);
            }
            let selected = self.archive.show(context, history_directory, Some(room_id));
            self.open = self.archive.is_open();
            return selected;
        }
        let width = (context.content_rect().width() - 52.0).clamp(416.0, 610.0);
        let mut close = false;
        let modal = crate::ui::dialog::modal(egui::Id::new("history_search"))
            .backdrop_color(Color32::from_black_alpha(145))
            .frame(crate::ui::dialog::frame(20))
            .show(context, |interface| {
                interface.set_width(width);
                interface.spacing_mut().item_spacing.y = 10.0;
                interface.horizontal(|interface| {
                    interface.label(RichText::new(tr!(search_history)).strong().size(21.0));
                    interface.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |interface| {
                            close = interface.button(tr!(close)).on_hover_text("Esc").clicked();
                        },
                    );
                });
                let filter_count = self.query.active_filters();
                let mut submit_first = false;
                interface.horizontal(|interface| {
                    let filter_width = 104.0;
                    let query_width = (interface.available_width() - filter_width - 8.0).max(220.0);
                    let field = egui::Frame::new()
                        .fill(control_surface_color())
                        .corner_radius(9)
                        .inner_margin(egui::Margin::symmetric(8, 3))
                        .show(interface, |interface| {
                            interface
                                .horizontal(|interface| {
                                    let (icon, _) = interface.allocate_exact_size(
                                        egui::Vec2::splat(23.0),
                                        egui::Sense::hover(),
                                    );
                                    controls::paint_icon(
                                        interface.painter(),
                                        icon.center(),
                                        Icon::Search,
                                        muted_text_color(),
                                    );
                                    interface.add(
                                        egui::TextEdit::singleline(&mut self.query.text)
                                            .char_limit(256)
                                            .frame(egui::Frame::NONE)
                                            .margin(egui::Margin::symmetric(0, 7))
                                            .desired_width(query_width - 47.0)
                                            .hint_text(tr!(search, room_name = room_name)),
                                    )
                                })
                                .inner
                        })
                        .inner;
                    if self.focus_query {
                        field.request_focus();
                        self.focus_query = false;
                    }
                    submit_first = field.lost_focus()
                        && interface.input(|input| input.key_pressed(egui::Key::Enter));
                    let label = if filter_count == 0 {
                        tr!(filters).to_owned()
                    } else {
                        tr!(filters_2, filter_count = filter_count)
                    };
                    if interface
                        .add(
                            egui::Button::new(label)
                                .selected(self.show_filters)
                                .corner_radius(9)
                                .min_size(egui::vec2(filter_width, 36.0)),
                        )
                        .clicked()
                    {
                        self.show_filters = !self.show_filters;
                    }
                });
                if self.show_filters {
                    Self::draw_filters(interface, &mut self.query);
                }
                if self.query.text.trim().is_empty() && self.query.active_filters() == 0 {
                    return None;
                }
                self.refresh(room_id, messages);
                if let Some(error) = &self.error {
                    interface.colored_label(danger_color(), error);
                    return None;
                }
                if self.matches.is_empty() {
                    interface.label(RichText::new(tr!(no_results_found)).color(muted_text_color()));
                    return None;
                }
                if submit_first && let Some(index) = self.matches.get(self.page * RESULTS_PER_PAGE)
                {
                    return Some(crate::chat::MessageKey::from(&messages[*index]));
                }
                self.draw_results(interface, messages)
            });
        if close || modal.inner.is_some() || modal.should_close() {
            self.close();
        }
        modal.inner.map(|message| (room_id.to_owned(), message))
    }

    fn draw_filters(interface: &mut egui::Ui, query: &mut Query) {
        egui::Frame::new()
            .fill(control_surface_color())
            .corner_radius(9)
            .inner_margin(10)
            .show(interface, |interface| {
                interface.horizontal(|interface| {
                    interface.add(
                        egui::TextEdit::singleline(&mut query.author)
                            .char_limit(128)
                            .desired_width(170.0)
                            .hint_text(tr!(author_name_or_id)),
                    );
                    egui::ComboBox::from_id_salt("search_file_filter")
                        .selected_text(query.files.label())
                        .show_ui(interface, |interface| {
                            for filter in [
                                FileFilter::All,
                                FileFilter::WithFiles,
                                FileFilter::WithoutFiles,
                            ] {
                                interface.selectable_value(
                                    &mut query.files,
                                    filter,
                                    filter.label(),
                                );
                            }
                        });
                });
                interface.horizontal_wrapped(|interface| {
                    interface.label(tr!(from));
                    interface.add(
                        egui::TextEdit::singleline(&mut query.after)
                            .char_limit(10)
                            .desired_width(101.0)
                            .hint_text(tr!(yyyy_mm_dd)),
                    );
                    interface.label(tr!(to));
                    interface.add(
                        egui::TextEdit::singleline(&mut query.before)
                            .char_limit(10)
                            .desired_width(101.0)
                            .hint_text(tr!(yyyy_mm_dd)),
                    );
                    if query.active_filters() > 0 && interface.button(tr!(reset_filters)).clicked()
                    {
                        query.author.clear();
                        query.after.clear();
                        query.before.clear();
                        query.files = FileFilter::All;
                    }
                });
            });
    }

    fn draw_results(
        &mut self,
        interface: &mut egui::Ui,
        messages: &[ChatMessage],
    ) -> Option<crate::chat::MessageKey> {
        let mut chosen = None;
        let window_height = interface.ctx().content_rect().height();
        let results_height =
            (window_height - if self.show_filters { 340.0 } else { 240.0 }).clamp(110.0, 384.0);
        egui::ScrollArea::vertical()
            .id_salt(("message_search_results", self.page))
            .max_height(results_height)
            .show(interface, |interface| {
                for &index in self
                    .matches
                    .iter()
                    .skip(self.page * RESULTS_PER_PAGE)
                    .take(RESULTS_PER_PAGE)
                {
                    let message = &messages[index];
                    let timestamp = crate::ui::message_time::format_message_time(
                        message.timestamp,
                        jiff::tz::TimeZone::system(),
                    );
                    let snippet: String = message
                        .text
                        .chars()
                        .take(140)
                        .map(|character| {
                            if character.is_whitespace() {
                                ' '
                            } else {
                                character
                            }
                        })
                        .collect();
                    let visible_text = if snippet.is_empty() {
                        message
                            .files()
                            .next()
                            .map_or(tr!(message_3), |file| file.name.as_str())
                    } else {
                        &snippet
                    };
                    let label = format!("{}  ·  {}     {}", message.name, timestamp, visible_text);
                    if controls::navigation_row(interface, &label, Some(Icon::Chat), false)
                        .on_hover_text(&label)
                        .clicked()
                    {
                        chosen = Some(crate::chat::MessageKey::from(message));
                    }
                }
            });
        let pages = self.matches.len().div_ceil(RESULTS_PER_PAGE);
        if pages > 1 {
            interface.horizontal(|interface| {
                if interface
                    .add_enabled(self.page > 0, egui::Button::new("‹"))
                    .on_hover_text(tr!(newer))
                    .clicked()
                {
                    self.page -= 1;
                }
                interface.label(
                    RichText::new(format!("{} / {pages}", self.page + 1)).color(muted_text_color()),
                );
                if interface
                    .add_enabled(self.page + 1 < pages, egui::Button::new("›"))
                    .on_hover_text(tr!(older))
                    .clicked()
                {
                    self.page += 1;
                }
            });
        }
        chosen
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_text_author_dates_and_attachments_are_filtered_together() {
        let messages = vec![ChatMessage {
            image_previews: Default::default(),
            attachments: vec![crate::networking::files::Attachment {
                id: "second".into(),
                name: "Второй.txt".into(),
                size: 0,
                sha256: "a".repeat(64),
            }],
            channel: crate::chat::channels::TextChannel::General,
            revision: None,
            id: "one".into(),
            author: "peer-key".into(),
            name: "Алиса".into(),
            text: "ЁЖИК нашёл".into(),
            timestamp: "2026-11-19T12:00:00Z"
                .parse::<jiff::Timestamp>()
                .unwrap()
                .as_second() as u64,
            attachment: Some(crate::networking::files::Attachment {
                id: "file".into(),
                name: "Отчёт.txt".into(),
                size: 1,
                sha256: String::new(),
            }),
            media: None,
            reply_to: None,
        }];
        let mut query = Query {
            text: "ёжик отчёт".into(),
            author: "АЛИС".into(),
            after: "2026-11-19".into(),
            before: "2026-11-19".into(),
            files: FileFilter::WithFiles,
        };
        assert_eq!(
            query.find(&messages, jiff::tz::TimeZone::UTC).unwrap(),
            vec![0]
        );
        query.text = "второй".into();
        assert_eq!(
            query.find(&messages, jiff::tz::TimeZone::UTC).unwrap(),
            vec![0]
        );
        query.files = FileFilter::WithoutFiles;
        assert!(
            query
                .find(&messages, jiff::tz::TimeZone::UTC)
                .unwrap()
                .is_empty()
        );
        query.after = "2026-11-20".into();
        assert!(query.find(&messages, jiff::tz::TimeZone::UTC).is_err());
        query.after = "bad-date".into();
        assert!(query.find(&messages, jiff::tz::TimeZone::UTC).is_err());
        let mut messages = messages;
        messages[0].timestamp = u64::MAX;
        query.after.clear();
        query.files = FileFilter::WithFiles;
        assert!(
            query
                .find(&messages, jiff::tz::TimeZone::UTC)
                .unwrap()
                .is_empty()
        );
    }
}
