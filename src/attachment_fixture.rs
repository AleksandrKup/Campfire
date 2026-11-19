use crate::{
    networking::{
        files,
        room::{self, Command, Event},
    },
    storage::DataPaths,
};
use anyhow::{Context, Result};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

struct FixtureHost {
    stop: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}
impl Drop for FixtureHost {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        files::FIXTURE_SEND_DELAY_MILLISECONDS.store(0, Ordering::Relaxed);
    }
}

#[test]
#[ignore = "Explicit local attachment GUI fixture; no microphone or real contacts"]
fn attachment_controls_ui_fixture() -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    let paths = DataPaths::initialize()?;
    let fixture = paths.settings.join("AttachmentFixture");
    let settings = fixture.join("Settings");
    std::fs::create_dir_all(&settings)?;
    let payload: Vec<u8> = (0..2 * 1024 * 1024)
        .map(|index| (index % 251) as u8)
        .collect();
    let source = fixture.join(format!("attachment-{}.bin", room::random_id()));
    std::fs::write(&source, &payload)?;
    let host = room::start(settings, "Тестовый отправитель".into(), None, true);
    let invite = loop {
        if let Event::Ready { mut invite, .. } =
            host.events.recv_timeout(Duration::from_secs(10))?
        {
            invite.name = "Проверка вложений".into();
            break invite;
        }
    };
    let profile_path = paths.settings.join("settings.json");
    let mut profile: serde_json::Value = serde_json::from_slice(&std::fs::read(&profile_path)?)?;
    profile["last_invite"] = invite.encode()?.into();
    profile["rooms"] = serde_json::json!([]);
    crate::storage::save_json(&profile_path, &profile)?;
    files::FIXTURE_SEND_DELAY_MILLISECONDS.store(500, Ordering::Relaxed);
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = stop.clone();
    let offered = Arc::new(Mutex::new(None));
    let captured = offered.clone();
    let worker = std::thread::spawn(move || {
        let mut sent = false;
        while !stopping.load(Ordering::Relaxed) {
            match host.events.recv_timeout(Duration::from_millis(100)) {
                Ok(Event::Members(members)) if members.len() > 1 && !sent => {
                    sent = host
                        .commands
                        .blocking_send(Command::Offer(source.clone()))
                        .is_ok();
                }
                Ok(Event::Message(message)) if message.attachment.is_some() => {
                    *captured.lock().unwrap() = message.attachment;
                }
                _ => {}
            }
        }
    });
    let host = FixtureHost {
        stop,
        worker: Some(worker),
    };
    let received = paths.files.clone();
    crate::run_interface(paths)?;
    drop(host);
    let attachment = offered
        .lock()
        .unwrap()
        .clone()
        .context("Fixture attachment was not offered")?;
    let path = files::existing_download(&received, &attachment)
        .context("Complete the fixture download before closing its window")?;
    anyhow::ensure!(std::fs::read(path)? == payload, "Fixture file bytes differ");
    Ok(())
}
