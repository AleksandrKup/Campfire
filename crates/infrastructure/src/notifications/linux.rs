use campfire_application::notifications::Delivery;
use std::{collections::HashMap, time::Duration};
use tokio::sync::Mutex;
use zbus::{Connection, zvariant::Value};

const SERVICE: &str = "org.freedesktop.Notifications";
const OBJECT_PATH: &str = "/org/freedesktop/Notifications";
const CALL_TIMEOUT: Duration = Duration::from_secs(2);
const EXPIRY_MS: i32 = 7_000;

#[derive(Default)]
pub(super) struct Native(Mutex<State>);

#[derive(Default)]
struct State {
    revision: u64,
    daemon: Option<Daemon>,
}

struct Daemon {
    connection: Connection,
    supports_markup: bool,
    current: Option<u32>,
}

impl Native {
    pub(super) async fn submit(&self, delivery: Delivery) {
        let mut state = self.0.lock().await;
        if delivery.revision <= state.revision {
            return;
        }
        state.revision = delivery.revision;
        if !matches!(
            tokio::time::timeout(CALL_TIMEOUT, state.apply(delivery)).await,
            Ok(Ok(()))
        ) {
            state.daemon = None;
        }
    }
}

impl State {
    async fn apply(&mut self, delivery: Delivery) -> zbus::Result<()> {
        let Some(mut body) = delivery.body else {
            if let Some(daemon) = &mut self.daemon
                && let Some(current) = daemon.current.take()
            {
                let _ = daemon
                    .connection
                    .call_method(
                        Some(SERVICE),
                        OBJECT_PATH,
                        Some(SERVICE),
                        "CloseNotification",
                        &current,
                    )
                    .await;
            }
            return Ok(());
        };
        if self.daemon.is_none() {
            let connection = Connection::session().await?;
            let capabilities = connection
                .call_method(
                    Some(SERVICE),
                    OBJECT_PATH,
                    Some(SERVICE),
                    "GetCapabilities",
                    &(),
                )
                .await?;
            let capabilities: Vec<String> = capabilities.body().deserialize()?;
            self.daemon = Some(Daemon {
                connection,
                supports_markup: capabilities
                    .iter()
                    .any(|capability| capability == "body-markup"),
                current: None,
            });
        }
        if let Some(daemon) = &mut self.daemon {
            if daemon.supports_markup {
                body = escape_markup(&body);
            }
            let title = delivery
                .sender
                .as_ref()
                .map_or("Campfire", |sender| sender.name.as_str());
            let avatar = delivery
                .sender
                .as_ref()
                .and_then(|sender| sender.avatar.as_ref());
            let (width, height, pixels) = avatar.map_or(
                (
                    64,
                    64,
                    include_bytes!("../../../../assets/Campfire.rgba").as_slice(),
                ),
                |avatar| {
                    (
                        avatar.width as i32,
                        avatar.height as i32,
                        avatar.rgba.as_ref(),
                    )
                },
            );
            let image_data = zbus::zvariant::Structure::from((
                width,
                height,
                width * 4,
                true,
                8_i32,
                4_i32,
                pixels,
            ));
            let hints = HashMap::from([
                ("image-data", Value::Structure(image_data)),
                ("suppress-sound", Value::new(true)),
                ("transient", Value::new(true)),
            ]);
            let actions: &[&str] = &[];
            let reply = daemon
                .connection
                .call_method(
                    Some(SERVICE),
                    OBJECT_PATH,
                    Some(SERVICE),
                    "Notify",
                    &(
                        "Campfire",
                        daemon.current.unwrap_or(0),
                        "",
                        title,
                        body,
                        actions,
                        hints,
                        EXPIRY_MS,
                    ),
                )
                .await?;
            daemon.current = Some(reply.body().deserialize()?);
        }
        Ok(())
    }
}

fn escape_markup(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        let entity = match character {
            '&' => "&amp;",
            '<' => "&lt;",
            '>' => "&gt;",
            '\'' => "&apos;",
            '"' => "&quot;",
            other => {
                escaped.push(other);
                continue;
            }
        };
        escaped.push_str(entity);
    }
    escaped
}
