use anyhow::{Context, Result, ensure};
use campfire_application::activation::{ActivationRequests, NextActivation};
#[cfg(test)]
use eframe::egui;
#[cfg(test)]
use ksni::TrayMethods;
#[cfg(test)]
use raw_window_handle::HasWindowHandle;
use sha2::{Digest, Sha256};
#[cfg(test)]
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::{
    fs, io,
    os::{
        linux::net::SocketAddrExt,
        unix::net::{SocketAddr, UnixListener, UnixStream},
    },
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
};
#[cfg(test)]
use tokio::sync::{mpsc as asynchronous, watch};

static INSTANCE: Mutex<Option<Weak<UnixListener>>> = Mutex::new(None);

/// The abstract socket leaves no persistent filesystem entry and is scoped
/// to the logged-in desktop session, independently of the portable directory.
pub struct InstanceGuard {
    _listener: Arc<UnixListener>,
}

impl InstanceGuard {
    pub fn acquire() -> Result<Option<Self>> {
        Self::bind(true)
    }

    pub(crate) fn acquire_for_update() -> Result<Option<Self>> {
        Self::bind(false)
    }

    fn bind(activate_existing: bool) -> Result<Option<Self>> {
        let session = ["XDG_SESSION_ID", "WAYLAND_DISPLAY", "DISPLAY"]
            .into_iter()
            .find_map(std::env::var_os);
        let digest = Sha256::digest(session.as_deref().unwrap_or_default().as_encoded_bytes());
        let name = format!(
            "campfire.{}.{digest:x}",
            rustix::process::geteuid().as_raw()
        );
        let address = SocketAddr::from_abstract_name(name.as_bytes())?;
        let listener = match UnixListener::bind_addr(&address) {
            Ok(listener) => listener,
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => {
                if activate_existing {
                    let _ = UnixStream::connect_addr(&address);
                }
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        };
        listener.set_nonblocking(true)?;
        let listener = Arc::new(listener);
        *INSTANCE.lock().unwrap() = Some(Arc::downgrade(&listener));
        Ok(Some(Self {
            _listener: listener,
        }))
    }
}

fn instance_listener() -> Option<Arc<UnixListener>> {
    INSTANCE.lock().unwrap().as_ref().and_then(Weak::upgrade)
}

pub(crate) struct NativeActivation {
    source: Option<Arc<UnixListener>>,
    listener: tokio::sync::OnceCell<tokio::net::UnixListener>,
}

impl Default for NativeActivation {
    fn default() -> Self {
        Self {
            source: instance_listener(),
            listener: tokio::sync::OnceCell::new(),
        }
    }
}

impl ActivationRequests for NativeActivation {
    fn next_request(&self) -> NextActivation<'_> {
        Box::pin(async {
            let source = self.source.as_deref()?;
            let result = async {
                let listener = self
                    .listener
                    .get_or_try_init(|| async {
                        tokio::net::UnixListener::from_std(source.try_clone()?)
                    })
                    .await?;
                listener.accept().await
            }
            .await;
            match result {
                Ok(_) => Some(()),
                Err(error) => {
                    eprintln!("Активация окна: {error}");
                    None
                }
            }
        })
    }
}

#[cfg(test)]
#[derive(Clone, Copy)]
pub enum DesktopAction {
    Show,
    Exit,
    ToggleStartup,
}

#[cfg(test)]
struct Tray {
    actions: mpsc::Sender<DesktopAction>,
    context: egui::Context,
}

#[cfg(test)]
impl Tray {
    fn send(&self, action: DesktopAction) {
        let _ = self.actions.send(action);
        self.context.request_repaint();
    }
}

#[cfg(test)]
impl ksni::Tray for Tray {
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

    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(DesktopAction::Show);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        [
            ("Открыть Campfire", DesktopAction::Show),
            (
                if startup_enabled() {
                    "Выключить автозапуск"
                } else {
                    "Включить автозапуск"
                },
                DesktopAction::ToggleStartup,
            ),
            ("Выйти", DesktopAction::Exit),
        ]
        .into_iter()
        .map(|(label, action)| {
            ksni::menu::StandardItem {
                label: label.into(),
                activate: Box::new(move |tray: &mut Self| tray.send(action)),
                ..Default::default()
            }
            .into()
        })
        .collect()
    }
}

#[cfg(test)]
enum Notification {
    Show(String),
    Dismiss,
}

#[cfg(test)]
pub struct DesktopIntegration {
    listener: Option<Arc<UnixListener>>,
    actions: mpsc::Receiver<DesktopAction>,
    notifications: asynchronous::Sender<Notification>,
    context: egui::Context,
    tray_visible: Arc<AtomicBool>,
    _shutdown: watch::Sender<()>,
}

#[cfg(test)]
impl DesktopIntegration {
    pub fn new(_window: &impl HasWindowHandle, context: &egui::Context) -> Result<Self> {
        let listener = instance_listener();
        let (actions, receiver) = mpsc::channel();
        let (notifications, incoming) = asynchronous::channel(8);
        let (shutdown, mut stopped) = watch::channel(());
        let tray_visible = Arc::new(AtomicBool::new(false));
        let visible = tray_visible.clone();
        let tray = Tray {
            actions,
            context: context.clone(),
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        std::thread::Builder::new()
            .name("campfire-desktop".into())
            .spawn(move || {
                runtime.block_on(async move {
                    let tray_task = tokio::spawn(async move {
                        if let Ok(handle) = tray.spawn().await {
                            visible.store(true, Ordering::Relaxed);
                            let _handle = handle;
                            std::future::pending::<()>().await;
                        }
                    });
                    tokio::select! {
                        _ = stopped.changed() => {},
                        _ = process_notifications(incoming) => { let _ = stopped.changed().await; },
                    }
                    tray_task.abort();
                });
            })?;
        Ok(Self {
            listener,
            actions: receiver,
            notifications,
            context: context.clone(),
            tray_visible,
            _shutdown: shutdown,
        })
    }

    pub fn actions(&self) -> Vec<DesktopAction> {
        let mut actions: Vec<_> = self.actions.try_iter().collect();
        if let Some(listener) = &self.listener {
            for _ in 0..32 {
                if listener.accept().is_err() {
                    break;
                }
                actions.push(DesktopAction::Show);
            }
        }
        actions
    }

    pub(crate) fn can_minimize(&self) -> bool {
        self.tray_visible.load(Ordering::Relaxed)
    }

    pub(crate) fn is_focused(&self) -> bool {
        self.context
            .input(|input| input.viewport().focused.unwrap_or(false))
    }

    pub(crate) fn notify(&self, body: &str) -> bool {
        self.notifications
            .try_send(Notification::Show(body.chars().take(512).collect()))
            .is_ok()
    }

    pub(crate) fn dismiss_notification(&self) {
        let _ = self.notifications.try_send(Notification::Dismiss);
    }
}

#[cfg(test)]
async fn process_notifications(
    mut incoming: asynchronous::Receiver<Notification>,
) -> zbus::Result<()> {
    let connection = zbus::Connection::session().await?;
    let proxy = zbus::Proxy::new(
        &connection,
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
    )
    .await?;
    let mut identifier = 0u32;
    while let Some(request) = incoming.recv().await {
        match request {
            Notification::Show(body) => {
                let actions: [&str; 0] = [];
                let hints = std::collections::HashMap::from([(
                    "suppress-sound",
                    zbus::zvariant::Value::from(true),
                )]);
                if let Ok(id) = proxy
                    .call(
                        "Notify",
                        &(
                            "Campfire", identifier, "", "Campfire", body, actions, hints, -1i32,
                        ),
                    )
                    .await
                {
                    identifier = id;
                }
            }
            Notification::Dismiss if identifier != 0 => {
                let _ = proxy
                    .call::<_, _, ()>("CloseNotification", &(identifier,))
                    .await;
                identifier = 0;
            }
            Notification::Dismiss => {}
        }
    }
    Ok(())
}

fn startup_file() -> Result<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute());
    let config = config
        .or_else(|| std::env::var_os("HOME").map(|path| PathBuf::from(path).join(".config")))
        .filter(|path| path.is_absolute())
        .context("Нет каталога конфигурации пользователя")?;
    Ok(config.join("autostart/campfire.desktop"))
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the Iced desktop has no startup controls yet")
)]
pub fn startup_enabled() -> bool {
    startup_file().is_ok_and(|file| file.is_file())
}

pub(crate) fn package_launcher() -> Option<&'static std::path::Path> {
    let launcher = std::path::Path::new("/usr/bin/campfire");
    (std::env::var_os("CAMPFIRE_INSTALLED_DEB").as_deref() == Some(std::ffi::OsStr::new("1"))
        && launcher.is_file())
    .then_some(launcher)
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the Iced desktop has no startup controls yet")
)]
pub fn set_startup(enabled: bool) -> Result<()> {
    let entry = startup_file()?;
    if enabled {
        let executable = match package_launcher() {
            Some(launcher) => launcher.to_path_buf(),
            None => std::env::current_exe()?,
        };
        let path = executable
            .to_str()
            .context("Путь приложения должен быть в UTF-8")?;
        ensure!(
            !path.chars().any(char::is_control),
            "Недопустимый путь приложения"
        );
        let mut command = String::from("\"");
        for character in path.chars() {
            match character {
                '\\' => command.push_str("\\\\\\\\"),
                '$' | '`' | '"' => {
                    command.push_str("\\\\");
                    command.push(character);
                }
                '%' => command.push_str("%%"),
                _ => command.push(character),
            }
        }
        command.push('"');
        fs::create_dir_all(entry.parent().unwrap())?;
        crate::storage::write_atomically(
            &entry,
            format!("[Desktop Entry]\nType=Application\nName=Campfire\nExec={command}\n")
                .as_bytes(),
        )?;
    } else if let Err(error) = fs::remove_file(entry)
        && error.kind() != io::ErrorKind::NotFound
    {
        return Err(error.into());
    }
    Ok(())
}
