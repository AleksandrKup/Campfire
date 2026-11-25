use anyhow::{Context, Result, ensure};
use campfire_application::activation::{ActivationRequests, NextActivation};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    os::{
        linux::net::SocketAddrExt,
        unix::net::{SocketAddr, UnixListener, UnixStream},
    },
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
};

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

#[cfg(any(test, feature = "ui-fixture"))]
fn startup_file() -> Result<PathBuf> {
    Ok(crate::storage::initialize()?
        .settings
        .join("TestStartup/campfire.desktop"))
}

#[cfg(not(any(test, feature = "ui-fixture")))]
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

#[expect(dead_code, reason = "the Iced desktop has no startup controls yet")]
pub fn startup_enabled() -> bool {
    startup_file().is_ok_and(|file| file.is_file())
}

pub(crate) fn package_launcher() -> Option<&'static std::path::Path> {
    let launcher = std::path::Path::new("/usr/bin/campfire");
    (std::env::var_os("CAMPFIRE_INSTALLED_DEB").as_deref() == Some(std::ffi::OsStr::new("1"))
        && launcher.is_file())
    .then_some(launcher)
}

#[expect(dead_code, reason = "the Iced desktop has no startup controls yet")]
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
        #[cfg(feature = "ui-fixture")]
        command.push_str(" --ui-fixture");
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
