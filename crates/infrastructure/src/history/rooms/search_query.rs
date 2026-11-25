use campfire_application::chat::history_search::{FileFilter, Filters, SearchError};
use campfire_domain::chat::ChatMessage;

pub(super) struct SearchPredicate {
    terms: Vec<String>,
    author: String,
    after: Option<jiff::civil::Date>,
    before: Option<jiff::civil::Date>,
    files: FileFilter,
    time_zone: jiff::tz::TimeZone,
}

impl SearchPredicate {
    pub(super) fn new(
        filters: &Filters,
        time_zone: jiff::tz::TimeZone,
    ) -> Result<Self, SearchError> {
        let parse_date = |text: &str| -> Result<Option<jiff::civil::Date>, SearchError> {
            if text.trim().is_empty() {
                Ok(None)
            } else {
                text.trim()
                    .parse()
                    .map(Some)
                    .map_err(|_| SearchError::InvalidDate)
            }
        };
        let after = parse_date(&filters.after)?;
        let before = parse_date(&filters.before)?;
        if after
            .zip(before)
            .is_some_and(|(after, before)| after > before)
        {
            return Err(SearchError::InvalidRange);
        }
        Ok(Self {
            terms: filters
                .text
                .to_lowercase()
                .split_whitespace()
                .map(str::to_owned)
                .collect(),
            author: filters.author.trim().to_lowercase(),
            after,
            before,
            files: filters.files,
            time_zone,
        })
    }

    pub(super) fn matches<R>(&self, message: &ChatMessage<R>) -> bool {
        if message.is_deleted()
            || (self.files == FileFilter::WithFiles && !message.has_files())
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
        if self.terms.is_empty() {
            return true;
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
