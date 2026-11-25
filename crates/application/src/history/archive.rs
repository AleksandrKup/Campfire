use std::{collections::HashMap, error::Error, fmt, sync::atomic::AtomicBool};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveReadError {
    Cancelled,
    DirectoryUnavailable,
    RoomUnavailable,
    ArchiveChanged,
    RecordUnreadable,
    MissingMessage,
}

impl fmt::Display for ArchiveReadError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(match self {
            Self::Cancelled => "Поиск отменён",
            Self::DirectoryUnavailable => "Не удалось прочитать папку истории",
            Self::RoomUnavailable => "История недоступна",
            Self::ArchiveChanged => "История изменилась. Обновите поиск",
            Self::RecordUnreadable => "Не удалось прочитать сообщение",
            Self::MissingMessage => "Сообщение больше недоступно. Обновите поиск",
        })
    }
}

impl Error for ArchiveReadError {}

/// Read saved history on a worker. Store match locations to page without retaining message bodies.
pub trait ArchiveSearch: Send + Sync {
    type Message;
    type Matches;
    type Cursor;
    type Page;
    type Hit;

    fn find_archive_matches(
        &self,
        matches: &dyn Fn(&Self::Message) -> bool,
        cancelled: &AtomicBool,
        only_room: Option<&str>,
    ) -> Result<Self::Matches, ArchiveReadError>;

    fn archive_page(
        &self,
        matches: &Self::Matches,
        names: &HashMap<String, String>,
        before: Option<&Self::Cursor>,
        cancelled: &AtomicBool,
    ) -> Result<Self::Page, ArchiveReadError>;

    fn archive_context(
        &self,
        hit: &Self::Hit,
        cancelled: &AtomicBool,
    ) -> Result<Vec<Self::Message>, ArchiveReadError>;
}
