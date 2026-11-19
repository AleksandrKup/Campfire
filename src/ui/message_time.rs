/// A malformed remote timestamp must not wrap into a plausible historic time.
pub fn format_message_time(timestamp_seconds: u64, time_zone: jiff::tz::TimeZone) -> String {
    format_timestamp(timestamp_seconds, time_zone, "%H:%M")
}

pub fn format_local_date_time(timestamp_seconds: u64, time_zone: jiff::tz::TimeZone) -> String {
    format_timestamp(timestamp_seconds, time_zone, "%d.%m.%Y %H:%M")
}

fn format_timestamp(timestamp_seconds: u64, time_zone: jiff::tz::TimeZone, format: &str) -> String {
    let Some(timestamp) = i64::try_from(timestamp_seconds)
        .ok()
        .and_then(|seconds| jiff::Timestamp::from_second(seconds).ok())
    else {
        return String::new();
    };
    timestamp.to_zoned(time_zone).strftime(format).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_valid_time_and_rejects_out_of_range_values() {
        assert_eq!(
            format_message_time(1_700_000_000, jiff::tz::TimeZone::UTC),
            "22:13"
        );
        assert!(format_message_time(u64::MAX, jiff::tz::TimeZone::UTC).is_empty());
        assert!(format_message_time(i64::MAX as u64, jiff::tz::TimeZone::UTC).is_empty());
        assert_eq!(
            format_local_date_time(1_700_000_000, jiff::tz::TimeZone::UTC),
            "14.11.2023 22:13"
        );
    }
}
