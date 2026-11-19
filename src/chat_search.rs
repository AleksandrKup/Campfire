use crate::network::ChatMessage;
use eframe::egui::{self, RichText};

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
            Self::All => "Все сообщения",
            Self::WithFiles => "С файлами",
            Self::WithoutFiles => "Без файлов",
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
    fn find(
        &self,
        messages: &[ChatMessage],
        time_zone: jiff::tz::TimeZone,
    ) -> Result<Vec<usize>, String> {
        let parse_date = |text: &str| -> Result<Option<jiff::civil::Date>, String> {
            if text.trim().is_empty() {
                Ok(None)
            } else {
                text.trim()
                    .parse()
                    .map(Some)
                    .map_err(|_| "Введите дату в формате ГГГГ-ММ-ДД".into())
            }
        };
        let after = parse_date(&self.after)?;
        let before = parse_date(&self.before)?;
        if after
            .zip(before)
            .is_some_and(|(after, before)| after > before)
        {
            return Err("Начало периода должно быть не позже конца".into());
        }
        let text = self.text.to_lowercase();
        let terms: Vec<_> = text.split_whitespace().collect();
        let author = self.author.trim().to_lowercase();
        Ok(messages
            .iter()
            .enumerate()
            .rev()
            .filter_map(|(index, message)| {
                if (self.files == FileFilter::WithFiles && message.attachment.is_none())
                    || (self.files == FileFilter::WithoutFiles && message.attachment.is_some())
                {
                    return None;
                }
                if !author.is_empty()
                    && !message.name.to_lowercase().contains(&author)
                    && !message.author.to_lowercase().contains(&author)
                {
                    return None;
                }
                if after.is_some() || before.is_some() {
                    let timestamp = i64::try_from(message.timestamp)
                        .ok()
                        .and_then(|seconds| jiff::Timestamp::from_second(seconds).ok())?;
                    let date = timestamp.to_zoned(time_zone.clone()).date();
                    if after.is_some_and(|after| date < after)
                        || before.is_some_and(|before| date > before)
                    {
                        return None;
                    }
                }
                let attachment = message
                    .attachment
                    .as_ref()
                    .map(|file| file.name.as_str())
                    .unwrap_or("");
                let media = message.media.as_ref().map_or("", |media| media.name());
                let content = format!(
                    "{}\n{}\n{}\n{}",
                    message.text, message.name, attachment, media
                )
                .to_lowercase();
                terms
                    .iter()
                    .all(|term| content.contains(term))
                    .then_some(index)
            })
            .collect())
    }
}

#[derive(Default)]
pub struct ChatSearch {
    open: bool,
    focus_query: bool,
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
    }
    pub fn is_open(&self) -> bool {
        self.open
    }
    pub fn reset_room(&mut self) {
        *self = Self::default();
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
        self.page = self.page.min(self.matches.len().saturating_sub(1) / 50);
        self.cache = Some(key);
    }

    pub fn show(
        &mut self,
        context: &egui::Context,
        room: Option<(&str, &str)>,
        messages: &[ChatMessage],
    ) -> Option<(String, String)> {
        if !self.open {
            return None;
        }
        let Some((room_id, room_name)) = room else {
            self.close();
            return None;
        };
        let mut open = true;
        let mut selected = None;
        egui::Window::new("Поиск в истории")
            .open(&mut open).default_width(560.0).default_height(540.0)
            .collapsible(false).resizable(true)
            .show(context, |interface| {
                interface.label(format!("Комната: {room_name}"));
                let query = interface.add(egui::TextEdit::singleline(&mut self.query.text).char_limit(256)
                    .hint_text("Слова в сообщении, имени автора или названии файла")
                    .desired_width(f32::INFINITY));
                if self.focus_query { query.request_focus(); self.focus_query = false; }
                interface.horizontal(|interface| {
                    interface.label("Автор");
                    interface.add(egui::TextEdit::singleline(&mut self.query.author).char_limit(128).hint_text("Имя или ID").desired_width(180.0));
                    egui::ComboBox::from_id_salt("search_file_filter")
                        .selected_text(self.query.files.label()).show_ui(interface, |interface| {
                            for filter in [FileFilter::All, FileFilter::WithFiles, FileFilter::WithoutFiles] {
                                interface.selectable_value(&mut self.query.files, filter, filter.label());
                            }
                        });
                });
                interface.horizontal(|interface| {
                    interface.label("С");
                    interface.add(egui::TextEdit::singleline(&mut self.query.after).char_limit(10).hint_text("ГГГГ-ММ-ДД").desired_width(110.0));
                    interface.label("По");
                    interface.add(egui::TextEdit::singleline(&mut self.query.before).char_limit(10).hint_text("ГГГГ-ММ-ДД").desired_width(110.0));
                    if interface.small_button("Сбросить").clicked() { self.query = Query::default(); }
                });
                interface.small("По локальной истории текущей комнаты. Все слова должны совпасть; даты включительно, часовой пояс Windows.");
                self.refresh(room_id, messages);
                if let Some(error) = &self.error { interface.colored_label(egui::Color32::LIGHT_RED, error); }
                interface.label(format!("Найдено: {}", self.matches.len()));
                interface.horizontal(|interface| {
                    if interface.add_enabled(self.page > 0, egui::Button::new("Новее")).clicked() { self.page -= 1; }
                    interface.label(format!("Страница {}", self.page + 1));
                    if interface.add_enabled((self.page + 1) * 50 < self.matches.len(), egui::Button::new("Старее")).clicked() { self.page += 1; }
                });
                egui::ScrollArea::vertical().id_salt("message_search_results").max_height(380.0).show(interface, |interface| {
                    for &index in self.matches.iter().skip(self.page * 50).take(50) {
                        let message = &messages[index];
                        interface.separator();
                        interface.label(RichText::new(&message.name).strong());
                        if let Some(timestamp) = i64::try_from(message.timestamp).ok()
                            .and_then(|seconds| jiff::Timestamp::from_second(seconds).ok()) {
                            interface.small(timestamp.to_zoned(jiff::tz::TimeZone::system()).strftime("%Y-%m-%d %H:%M").to_string());
                        }
                        interface.label(message.text.chars().take(220).map(|character| if character.is_whitespace() { ' ' } else { character }).collect::<String>());
                        if let Some(file) = &message.attachment { interface.label(format!("Файл: {}", file.name)); }
                        if interface.small_button("Перейти к сообщению").clicked() { selected = Some((room_id.into(), message.id.clone())); }
                    }
                });
            });
        self.open = open && selected.is_none();
        selected
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_text_author_dates_and_attachments_are_filtered_together() {
        let messages = vec![ChatMessage {
            id: "one".into(),
            author: "peer-key".into(),
            name: "Алиса".into(),
            text: "ЁЖИК нашёл".into(),
            timestamp: "2026-11-19T12:00:00Z"
                .parse::<jiff::Timestamp>()
                .unwrap()
                .as_second() as u64,
            attachment: Some(crate::files::Attachment {
                id: "file".into(),
                name: "Отчёт.txt".into(),
                size: 1,
                sha256: String::new(),
            }),
            media: None,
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
