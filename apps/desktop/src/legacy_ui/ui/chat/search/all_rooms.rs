use crate::localization::tr;

use super::{ChatSearch, Query, predicate};
use crate::history::{
    HistoryService,
    archive::{ArchiveHit, ArchiveKey, ArchivePage, SearchMatches},
};
use crate::ui::theme::{danger_color, muted_text_color};
use eframe::egui::{self, RichText};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

enum JobResult {
    Page(ArchivePage, Arc<SearchMatches>),
    Context(Vec<crate::chat::ChatMessage>),
}
enum SearchAction {
    Select(Box<ArchiveHit>),
    Back,
    Newer,
    Older(ArchiveKey),
    Context,
    Jump,
}

struct Selection {
    hit: ArchiveHit,
    context: Option<Vec<crate::chat::ChatMessage>>,
}

#[derive(Default)]
pub(crate) struct AllRoomsSearch {
    open: bool,
    focus: bool,
    show_filters: bool,
    query: Query,
    names: HashMap<String, String>,
    only_room: Option<String>,
    changed_at: Option<Instant>,
    cursors: Vec<ArchiveKey>,
    page: Option<ArchivePage>,
    matches: Option<Arc<SearchMatches>>,
    selection: Option<Selection>,
    worker: Option<mpsc::Receiver<Result<JobResult, String>>>,
    cancelled: Option<Arc<AtomicBool>>,
    error: Option<String>,
    reset_results_scroll: bool,
    reset_context_scroll: bool,
}

impl Drop for AllRoomsSearch {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl AllRoomsSearch {
    pub(crate) fn invalidate(&mut self) {
        self.cancel();
        self.cursors.clear();
        self.page = None;
        self.matches = None;
        self.selection = None;
        self.error = None;
        self.changed_at = self.open.then(Instant::now);
        self.reset_results_scroll = true;
        self.reset_context_scroll = true;
    }
    pub(crate) fn open(&mut self, names: HashMap<String, String>) {
        self.cancel();
        self.open = true;
        self.focus = true;
        self.names = names;
        self.only_room = None;
        self.changed_at = Some(Instant::now());
        self.cursors.clear();
        self.page = None;
        self.matches = None;
        self.selection = None;
        self.error = None;
    }
    pub(super) fn open_room(&mut self, room_id: &str, room_name: &str) {
        self.open(HashMap::from([(room_id.into(), room_name.into())]));
        self.only_room = Some(room_id.into());
    }
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }
    pub(super) fn close(&mut self) {
        self.cancel();
        self.open = false;
        self.selection = None;
        self.page = None;
        self.matches = None;
    }
    fn cancel(&mut self) {
        if let Some(cancelled) = self.cancelled.take() {
            cancelled.store(true, Ordering::Relaxed);
        }
        self.worker = None;
    }
    fn poll(&mut self) {
        let Some(worker) = &self.worker else {
            return;
        };
        let result = match worker.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err(tr!(search_interrupted).into()),
        };
        self.worker = None;
        self.cancelled = None;
        match result {
            Ok(JobResult::Page(page, matches)) => {
                self.page = Some(page);
                self.matches = Some(matches);
                self.reset_results_scroll = true;
            }
            Ok(JobResult::Context(messages)) => {
                if let Some(selection) = &mut self.selection {
                    selection.context = Some(messages);
                    self.reset_context_scroll = true;
                }
            }
            Err(error) => self.error = Some(error),
        }
    }
    fn spawn(
        &mut self,
        context: &egui::Context,
        task: impl FnOnce(Arc<AtomicBool>) -> Result<JobResult, String> + Send + 'static,
    ) {
        self.cancel();
        self.error = None;
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = cancelled.clone();
        let (sender, receiver) = mpsc::channel();
        let repaint = context.clone();
        match std::thread::Builder::new()
            .name("campfire-history-search".into())
            .spawn(move || {
                let _ = sender.send(task(worker_cancelled));
                repaint.request_repaint();
            }) {
            Ok(_) => {
                self.worker = Some(receiver);
                self.cancelled = Some(cancelled);
            }
            Err(_) => self.error = Some(tr!(could_not_start_search).into()),
        }
    }
    fn search(&mut self, context: &egui::Context, history: &HistoryService) {
        self.changed_at = None;
        self.page = None;
        self.selection = None;
        let history = history.clone();
        let names = self.names.clone();
        let query = self.query.clone();
        let before = self.cursors.last().cloned();
        let only_room = self.only_room.clone();
        let matches = self.matches.clone();
        self.spawn(context, move |cancelled| {
            let matches = match matches {
                Some(matches) => matches,
                None => {
                    let predicate = predicate(&query, jiff::tz::TimeZone::system())?;
                    Arc::new(
                        history
                            .find_archive_matches(
                                &|message| predicate.matches(message),
                                &cancelled,
                                only_room.as_deref(),
                            )
                            .map_err(|error| error.to_string())?,
                    )
                }
            };
            let page = history
                .archive_page(&matches, &names, before.as_ref(), &cancelled)
                .map_err(|error| error.to_string())?;
            Ok(JobResult::Page(page, matches))
        });
    }
    pub(crate) fn show(
        &mut self,
        context: &egui::Context,
        history: &HistoryService,
        current_room: Option<&str>,
    ) -> Option<(String, crate::chat::MessageKey)> {
        if !self.open {
            return None;
        }
        self.poll();
        let mut close = false;
        let modal = crate::ui::dialog::modal(egui::Id::new("all_rooms_history_search"))
            .backdrop_color(egui::Color32::from_black_alpha(145))
            .frame(crate::ui::dialog::frame(20))
            .show(context, |interface| {
                self.draw_dialog(interface, context, history, current_room, &mut close)
            });
        let should_close = modal.should_close();
        let mut jump = None;
        if let Some(action) = modal.inner {
            match action {
                SearchAction::Select(hit) => {
                    self.selection = Some(Selection {
                        hit: *hit,
                        context: None,
                    });
                    self.reset_context_scroll = true;
                }
                SearchAction::Back => {
                    self.cancel();
                    self.selection = None;
                }
                SearchAction::Newer => {
                    self.cursors.pop();
                    self.search(context, history);
                }
                SearchAction::Older(key) => {
                    self.cursors.push(key);
                    self.search(context, history);
                }
                SearchAction::Context => {
                    if let Some(selection) = &self.selection {
                        let history = history.clone();
                        let hit = selection.hit.clone();
                        self.spawn(context, move |cancelled| {
                            history
                                .archive_context(&hit, &cancelled)
                                .map(JobResult::Context)
                                .map_err(|error| error.to_string())
                        });
                    }
                }
                SearchAction::Jump => {
                    if let Some(selection) = &self.selection {
                        jump = Some((
                            selection.hit.room_id().to_owned(),
                            crate::chat::MessageKey::from(&selection.hit.message),
                        ));
                        close = true;
                    }
                }
            }
        }
        if close || should_close {
            self.close();
        }
        jump
    }
    fn draw_dialog(
        &mut self,
        interface: &mut egui::Ui,
        context: &egui::Context,
        history: &HistoryService,
        current_room: Option<&str>,
        close: &mut bool,
    ) -> Option<SearchAction> {
        interface.set_width((context.content_rect().width() - 70.0).clamp(440.0, 760.0));
        interface.horizontal(|interface| {
            interface.heading(if self.only_room.is_some() {
                tr!(search_room_history)
            } else {
                tr!(search_all_rooms)
            });
            *close = interface.button(tr!(close)).on_hover_text("Esc").clicked();
        });
        let old_query = self.query.clone();
        let mut refresh = false;
        interface.horizontal(|interface| {
            let field = interface.add(
                egui::TextEdit::singleline(&mut self.query.text)
                    .char_limit(256)
                    .desired_width((interface.available_width() - 180.0).max(200.0))
                    .hint_text(tr!(message_text_or_file_name)),
            );
            if self.focus {
                field.request_focus();
                self.focus = false;
            }
            refresh =
                field.lost_focus() && interface.input(|input| input.key_pressed(egui::Key::Enter));
            if interface.button(tr!(filters)).clicked() {
                self.show_filters = !self.show_filters;
            }
            refresh |= interface.button(tr!(refresh)).clicked();
        });
        if self.show_filters {
            ChatSearch::draw_filters(interface, &mut self.query);
        }
        if old_query != self.query {
            self.cancel();
            self.changed_at = Some(Instant::now());
            self.cursors.clear();
            self.selection = None;
            self.page = None;
            self.matches = None;
            self.error = None;
        }
        if refresh {
            self.cursors.clear();
            self.matches = None;
            self.changed_at = Some(Instant::now() - Duration::from_secs(1));
        }
        let active = !self.query.text.trim().is_empty() || self.query.active_filters() > 0;
        if active
            && self
                .changed_at
                .is_some_and(|changed| changed.elapsed() >= Duration::from_millis(300))
        {
            self.search(context, history);
        }
        if !active {
            self.changed_at = None;
        }
        if self.changed_at.is_some() {
            context.request_repaint_after(Duration::from_millis(100));
        }
        if !active {
            interface.label(tr!(enter_search_terms_or_set_filters_to_search_messages));
            return None;
        }
        if let Some(error) = &self.error {
            interface.colored_label(danger_color(), error);
        }
        if self.worker.is_some() {
            interface.spinner();
            interface.label(tr!(reading_saved_history));
        }
        if let Some(selection) = &self.selection {
            let reset_scroll = std::mem::take(&mut self.reset_context_scroll);
            self.draw_selection(interface, selection, current_room, reset_scroll)
        } else {
            self.draw_page(interface)
        }
    }

    fn draw_page(&mut self, interface: &mut egui::Ui) -> Option<SearchAction> {
        let page = self.page.as_ref()?;
        interface.label(tr!(results_page, page.total, self.cursors.len() + 1));
        if page.skipped_lines > 0 || page.unavailable_files > 0 {
            interface.colored_label(
                muted_text_color(),
                tr!(
                    corrupt_lines_skipped_files_unavailable,
                    page.skipped_lines,
                    page.unavailable_files
                ),
            );
        }
        if page.hits.is_empty() {
            interface.label(tr!(no_results_found));
        }
        let mut action = None;
        let mut results = egui::ScrollArea::vertical()
            .id_salt("all_history_results")
            .max_height((interface.ctx().content_rect().height() - 320.0).clamp(120.0, 380.0));
        if std::mem::take(&mut self.reset_results_scroll) {
            results = results.vertical_scroll_offset(0.0);
        }
        results.show(interface, |interface| {
            for hit in &page.hits {
                let snippet: String = hit
                    .message
                    .text
                    .chars()
                    .take(120)
                    .map(|character| {
                        if character.is_whitespace() {
                            ' '
                        } else {
                            character
                        }
                    })
                    .collect();
                let label = format!(
                    "{} · {} · {}",
                    hit.room_name,
                    hit.message.name,
                    if snippet.is_empty() {
                        hit.message
                            .files()
                            .next()
                            .map_or(tr!(message_3), |file| file.name.as_str())
                    } else {
                        &snippet
                    }
                );
                if interface
                    .add(
                        egui::Button::new(label)
                            .wrap()
                            .min_size(egui::vec2(interface.available_width(), 32.0)),
                    )
                    .clicked()
                {
                    action = Some(SearchAction::Select(Box::new(hit.clone())));
                }
            }
        });
        interface.horizontal(|interface| {
            if interface
                .add_enabled(!self.cursors.is_empty(), egui::Button::new(tr!(newer)))
                .clicked()
            {
                action = Some(SearchAction::Newer);
            }
            if interface
                .add_enabled(page.has_older, egui::Button::new(tr!(older)))
                .clicked()
                && let Some(last) = page.hits.last()
            {
                action = Some(SearchAction::Older(last.key.clone()));
            }
        });
        action
    }
    fn draw_selection(
        &self,
        interface: &mut egui::Ui,
        selection: &Selection,
        current_room: Option<&str>,
        reset_scroll: bool,
    ) -> Option<SearchAction> {
        let mut action = None;
        interface.horizontal(|interface| {
            if interface.button(tr!(back_to_results)).clicked() {
                action = Some(SearchAction::Back);
            }
            if interface
                .add_enabled(self.worker.is_none(), egui::Button::new(tr!(show_context)))
                .clicked()
            {
                action = Some(SearchAction::Context);
            }
            if current_room == Some(selection.hit.room_id())
                && interface.button(tr!(go_to_chat)).clicked()
            {
                action = Some(SearchAction::Jump);
            }
        });
        interface.label(RichText::new(&selection.hit.room_name).strong());
        let message_height = (interface.ctx().content_rect().height() - 360.0).clamp(
            100.0,
            if selection.context.is_some() {
                380.0
            } else {
                180.0
            },
        );
        egui::ScrollArea::vertical()
            .id_salt("all_history_message")
            .min_scrolled_height(message_height)
            .max_height(message_height)
            .auto_shrink([false, false])
            .show(interface, |interface| {
                let messages = selection
                    .context
                    .as_deref()
                    .unwrap_or(std::slice::from_ref(&selection.hit.message));
                for message in messages {
                    let selected = message.id == selection.hit.message.id
                        && message.author == selection.hit.message.author;
                    let time = crate::ui::message_time::format_message_time(
                        message.timestamp,
                        jiff::tz::TimeZone::system(),
                    );
                    let heading = interface.label(
                        RichText::new(format!(
                            "{} · {time}{}",
                            message.name,
                            if selected { tr!(matching_message) } else { "" }
                        ))
                        .strong(),
                    );
                    if selected && reset_scroll {
                        heading.scroll_to_me(Some(egui::Align::Center));
                    }
                    super::super::formatting::show(interface, &message.text);
                    for attachment in message.files() {
                        interface.label(tr!(file, attachment.name));
                    }
                    if let Some(media) = &message.media {
                        interface.label(media.name());
                    }
                    interface.separator();
                }
            });
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn journal_replacement_invalidates_page_context_and_a_late_worker_reply() {
        let root = crate::storage::test_fixture_root().join(format!(
            "search-invalidation-{}",
            crate::identifiers::random_id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let room = "d".repeat(64);
        let message: crate::chat::ChatMessage = serde_json::from_value(
            serde_json::json!({"id":"expired","author":"author","name":"Друг","text":"Старое сообщение","timestamp":0}),
        ).unwrap();
        std::fs::write(
            root.join(format!("{room}.jsonl")),
            serde_json::to_vec(&message).unwrap(),
        )
        .unwrap();
        let query = Query {
            text: "Старое".into(),
            ..Default::default()
        };
        let history = crate::history::start(root.clone());
        let cancelled = AtomicBool::new(false);
        let predicate = predicate(&query, jiff::tz::TimeZone::system()).unwrap();
        let matches = history
            .find_archive_matches(&|message| predicate.matches(message), &cancelled, None)
            .unwrap();
        let page = history
            .archive_page(&matches, &HashMap::new(), None, &cancelled)
            .unwrap();
        let hit = page.hits[0].clone();
        let cancellation = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = mpsc::channel();
        let mut search = AllRoomsSearch {
            open: true,
            query,
            page: Some(page),
            matches: Some(Arc::new(SearchMatches::default())),
            selection: Some(Selection {
                hit: hit.clone(),
                context: Some(vec![message.clone()]),
            }),
            cursors: vec![hit.key],
            worker: Some(receiver),
            cancelled: Some(cancellation.clone()),
            focus: false,
            show_filters: false,
            names: HashMap::new(),
            only_room: None,
            changed_at: None,
            error: None,
            reset_results_scroll: false,
            reset_context_scroll: false,
        };
        search.invalidate();
        assert!(cancellation.load(Ordering::Relaxed));
        assert!(sender.send(Ok(JobResult::Context(vec![message]))).is_err());
        search.poll();
        assert!(search.page.is_none());
        assert!(search.matches.is_none());
        assert!(search.selection.is_none());
        assert!(search.cursors.is_empty());
        assert!(search.changed_at.is_some());
        assert!(search.is_open());
        assert_eq!(search.query.text, "Старое");
        drop(search);
        assert!(root.starts_with(crate::storage::test_fixture_root()));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "Explicit saved-history GUI fixture; synthetic messages, no room connection or microphone"]
    fn all_history_ui_fixture() -> anyhow::Result<()> {
        crate::validate_ui_fixture_directory()?;
        let paths = crate::storage::initialize()?;
        let rooms = ["1".repeat(64), "2".repeat(64)];
        let mut before = Vec::new();
        for (room_index, room_id) in rooms.iter().enumerate() {
            let path = paths.chats.join(format!("{room_id}.jsonl"));
            let mut file = std::fs::File::create(&path)?;
            for index in 0..70 {
                let message = crate::chat::ChatMessage {
                    attachments: Vec::new(),
                    image_previews: Default::default(),
                    channel: crate::chat::channels::TextChannel::General,
                    revision: None,
                    id: format!("message-{index}"),
                    author: "synthetic-author".into(),
                    name: "Тестовый участник".into(),
                    text: format!("Костёр: сообщение {index} из комнаты {}", room_index + 1),
                    timestamp: 1_795_000_000 + index,
                    attachment: None,
                    media: None,
                    reply_to: None,
                };
                serde_json::to_writer(&mut file, &message)?;
                file.write_all(b"\n")?;
            }
            drop(file);
            before.push((path.clone(), std::fs::read(&path)?));
        }
        let settings = serde_json::json!({"name":"History fixture","close_to_tray":false,"rooms":[
            {"id":rooms[0],"name":"Первая комната","invite":""},
            {"id":rooms[1],"name":"Вторая комната","invite":""}
        ]});
        std::fs::write(
            paths.settings.join("settings.json"),
            serde_json::to_vec(&settings)?,
        )?;
        crate::run_interface(paths.clone())?;
        for (path, bytes) in before {
            anyhow::ensure!(std::fs::read(path)? == bytes, "Search modified history");
        }
        let settings: serde_json::Value =
            serde_json::from_slice(&std::fs::read(paths.settings.join("settings.json"))?)?;
        anyhow::ensure!(settings["last_invite"] == "", "Search joined a room");
        Ok(())
    }
}
