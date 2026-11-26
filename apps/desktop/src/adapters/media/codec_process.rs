pub(crate) use campfire_media::serve;

pub(crate) fn is_worker() -> bool {
    std::env::args_os()
        .nth(1)
        .is_some_and(|argument| argument == campfire_media::WORKER_ARGUMENT)
}

#[test]
#[ignore = "Entry point for the private media worker of a slot fixture"]
fn worker_entry() -> anyhow::Result<()> {
    crate::validate_ui_fixture_directory()?;
    if std::env::var_os("CAMPFIRE_TEST_CODEC_PIPE").is_none() {
        return Ok(());
    }
    serve()
}

#[cfg(test)]
mod channel {
    mod tests {
        #[test]
        fn bounded_messages_preserve_binary_frames_and_check_lengths_before_reading() {
            crate::media::install_fixture_host();
            campfire_media::test_support::bounded_messages_preserve_binary_frames_and_check_lengths_before_reading()
        }
    }
}
