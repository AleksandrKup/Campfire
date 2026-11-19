use anyhow::{Result, ensure};
use std::{
    io::BufRead,
    sync::atomic::{AtomicBool, Ordering},
};

const MAX_RECORD_BYTES: usize = 512 * 1024;

pub(super) enum RecordLine {
    End,
    Bytes(Vec<u8>),
    Oversized,
}

pub(super) fn read_record_line(
    reader: &mut impl BufRead,
    preserve_oversized: &mut impl FnMut(&[u8]) -> Result<()>,
    cancelled: Option<&AtomicBool>,
) -> Result<RecordLine> {
    let mut bytes = vec![];
    let mut oversized = false;
    loop {
        ensure!(
            !cancelled.is_some_and(|flag| flag.load(Ordering::Relaxed)),
            "Очистка отменена"
        );
        let buffer = reader.fill_buf()?;
        if buffer.is_empty() {
            return Ok(if oversized {
                RecordLine::Oversized
            } else if bytes.is_empty() {
                RecordLine::End
            } else {
                RecordLine::Bytes(bytes)
            });
        }
        let length = buffer
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(buffer.len(), |index| index + 1);
        let complete = buffer[length - 1] == b'\n';
        if !oversized && bytes.len().saturating_add(length) <= MAX_RECORD_BYTES {
            bytes.extend_from_slice(&buffer[..length]);
        } else {
            if !oversized {
                preserve_oversized(&bytes)?;
                bytes.clear();
                oversized = true;
            }
            preserve_oversized(&buffer[..length])?;
        }
        reader.consume(length);
        if complete {
            return Ok(if oversized {
                RecordLine::Oversized
            } else {
                RecordLine::Bytes(bytes)
            });
        }
    }
}
