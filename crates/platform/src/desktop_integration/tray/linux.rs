use super::{State, TrayEvent};
use ksni::TrayMethods;
use std::{sync::Arc, thread, time::Duration};
use tokio::sync::oneshot;

pub(super) struct Worker {
    stop: Option<oneshot::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Worker {
    pub(super) fn start(state: Arc<State>) -> anyhow::Result<Self> {
        let (stop, mut stopped) = oneshot::channel();
        let mut labels = state.labels.subscribe();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let thread = thread::Builder::new().name("campfire-tray".into()).spawn(move || {
            runtime.block_on(async move {
                let tray = Indicator(state.clone());
                let handle = tokio::select! {
                    _ = &mut stopped => return,
                    result = tray.spawn() => match result {
                        Ok(handle) => handle,
                        Err(error) => {
                            eprintln!("system tray: {error}");
                            return;
                        }
                    },
                };
                state.send(TrayEvent::Availability(true));
                let wait_closed = async {
                    while !handle.is_closed() {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                };
                let update_labels = async {
                    while labels.changed().await.is_ok() {
                        if handle.update(|_| ()).await.is_none() {
                            break;
                        }
                    }
                };
                tokio::select! {
                    _ = &mut stopped => {
                        let _ = tokio::time::timeout(Duration::from_secs(1), handle.shutdown()).await;
                    }
                    _ = wait_closed => state.send(TrayEvent::Availability(false)),
                    _ = update_labels => state.send(TrayEvent::Availability(false)),
                }
            });
        })?;
        Ok(Self {
            stop: Some(stop),
            thread: Some(thread),
        })
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Indicator(Arc<State>);

impl ksni::Tray for Indicator {
    fn id(&self) -> String {
        "campfire".into()
    }

    fn title(&self) -> String {
        "Campfire".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        let data = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/Campfire.rgba"
        ))
        .chunks_exact(4)
        .flat_map(|rgba| [rgba[3], rgba[0], rgba[1], rgba[2]])
        .collect();
        vec![ksni::Icon {
            width: 64,
            height: 64,
            data,
        }]
    }

    fn activate(&mut self, _: i32, _: i32) {
        self.0.send(TrayEvent::Show);
    }

    fn menu_about_to_show(&mut self) {}

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        let labels = self.0.labels();
        let item = |label: &str, event| {
            ksni::menu::StandardItem {
                label: label.into(),
                activate: Box::new(move |tray: &mut Self| tray.0.send(event)),
                ..Default::default()
            }
            .into()
        };
        vec![
            item(labels.open, TrayEvent::Show),
            ksni::menu::CheckmarkItem {
                label: labels.startup.into(),
                checked: self.0.startup(),
                activate: Box::new(|tray: &mut Self| tray.0.send(TrayEvent::ToggleStartup)),
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            item(labels.exit, TrayEvent::Exit),
        ]
    }

    fn watcher_online(&self) {
        self.0.send(TrayEvent::Availability(true));
    }

    fn watcher_offline(&self, _: ksni::OfflineReason) -> bool {
        self.0.send(TrayEvent::Availability(false));
        true
    }
}
