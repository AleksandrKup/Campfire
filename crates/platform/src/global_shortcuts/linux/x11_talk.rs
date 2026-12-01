use super::TalkShortcut;
use anyhow::{Context, Result};
use x11rb::{
    connection::Connection, protocol::xproto::ConnectionExt, rust_connection::RustConnection,
};

pub(in crate::global_shortcuts) struct Keyboard {
    connection: RustConnection,
    keys: Vec<Vec<u8>>,
}

impl Keyboard {
    pub(in crate::global_shortcuts) fn new(shortcut: TalkShortcut) -> Result<Self> {
        let (connection, _) = x11rb::connect(None)?;
        let setup = connection.setup();
        let min_keycode = setup.min_keycode;
        let count = setup.max_keycode - min_keycode + 1;
        let mapping = connection
            .get_keyboard_mapping(min_keycode, count)?
            .reply()?;
        let symbols_per_key = usize::from(mapping.keysyms_per_keycode);
        anyhow::ensure!(symbols_per_key != 0, "Пустая раскладка X11");

        let key = match shortcut.virtual_key {
            0x20 | 0x30..=0x39 => vec![u32::from(shortcut.virtual_key)],
            0x41..=0x5a => vec![
                u32::from(shortcut.virtual_key + 0x20),
                u32::from(shortcut.virtual_key),
            ],
            0x70..=0x7b => vec![0xffbe + u32::from(shortcut.virtual_key - 0x70)],
            _ => anyhow::bail!("Эта клавиша недоступна в X11"),
        };
        let mut required = vec![key];
        if shortcut.control {
            required.push(vec![0xffe3, 0xffe4]);
        }
        if shortcut.shift {
            required.push(vec![0xffe1, 0xffe2]);
        }
        if shortcut.alt {
            required.push(vec![0xffe9, 0xffea]);
        }
        let keys: Option<Vec<Vec<_>>> = required
            .iter()
            .map(|symbols| {
                let codes: Vec<_> = mapping
                    .keysyms
                    .chunks_exact(symbols_per_key)
                    .enumerate()
                    .filter(|(_, available)| {
                        available.iter().any(|symbol| symbols.contains(symbol))
                    })
                    .map(|(offset, _)| min_keycode + offset as u8)
                    .collect();
                (!codes.is_empty()).then_some(codes)
            })
            .collect();
        let keys = keys.context("Клавиша не найдена в раскладке X11")?;
        Ok(Self { connection, keys })
    }

    pub(in crate::global_shortcuts) fn pressed(&self) -> bool {
        let Ok(query) = self.connection.query_keymap() else {
            return false;
        };
        query.reply().is_ok_and(|reply| {
            self.keys.iter().all(|codes| {
                codes
                    .iter()
                    .any(|code| reply.keys[usize::from(code / 8)] & (1 << (code % 8)) != 0)
            })
        })
    }
}
