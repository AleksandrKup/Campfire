use super::{ACTION_COUNT, Action, Binding, TalkShortcut, Wakeup, label};
use anyhow::{Context, Result};
use ashpd::desktop::{
    CreateSessionOptions,
    global_shortcuts::{
        BindShortcutsOptions, GlobalShortcuts, NewShortcut, Shortcut, ShortcutsChanged,
    },
};
use futures_util::StreamExt;
use std::{sync::mpsc, time::Duration};
use tokio::sync::oneshot;

pub(in crate::global_shortcuts) const TALK: usize = ACTION_COUNT;
pub(in crate::global_shortcuts) const SLOT_COUNT: usize = ACTION_COUNT + 1;
const IDS: [&str; SLOT_COUNT] = [
    "mute",
    "deafen",
    "fullscreen",
    "call-chat",
    "overlay",
    "push-to-talk",
];

pub(in crate::global_shortcuts) enum Event {
    Bound([bool; SLOT_COUNT]),
    Key { slot: usize, down: bool },
    Unavailable,
}

pub(in crate::global_shortcuts) struct Registration {
    pub(in crate::global_shortcuts) events: mpsc::Receiver<Event>,
    _stop: oneshot::Sender<()>,
}

impl Registration {
    pub(in crate::global_shortcuts) fn start(
        active: [Option<Binding>; ACTION_COUNT],
        talk: Option<TalkShortcut>,
        wakeup: Wakeup,
    ) -> Result<Option<Self>> {
        let mut shortcuts: Vec<_> = active
            .into_iter()
            .enumerate()
            .filter_map(|(index, binding)| {
                Some(shortcut(index, label(Action::ALL[index]), binding?))
            })
            .collect();
        if let Some(talk) = talk.filter(|talk| !matches!(talk.virtual_key, 0x05 | 0x06)) {
            shortcuts.push(shortcut(
                TALK,
                "Push-to-Talk",
                Binding {
                    virtual_key: talk.virtual_key,
                    control: talk.control,
                    alt: talk.alt,
                    shift: talk.shift,
                },
            ));
        }
        if shortcuts.is_empty() {
            return Ok(None);
        }
        let (sender, events) = mpsc::channel();
        let (stop, stopped) = oneshot::channel();
        std::thread::Builder::new()
            .name("campfire-global-shortcuts".into())
            .spawn(move || {
                let emit = |event| {
                    if sender.send(event).is_ok() {
                        wakeup();
                    }
                };
                if let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    runtime.block_on(async {
                        tokio::select! {
                            _ = stopped => {},
                            _ = run(shortcuts, &emit) => emit(Event::Unavailable),
                        }
                    });
                } else {
                    emit(Event::Unavailable);
                }
            })?;
        Ok(Some(Self {
            events,
            _stop: stop,
        }))
    }
}

fn shortcut(index: usize, name: &str, binding: Binding) -> NewShortcut {
    NewShortcut::new(IDS[index], name).preferred_trigger(trigger(binding).as_str())
}

fn trigger(binding: Binding) -> String {
    let key = match binding.virtual_key {
        0x20 => "space".into(),
        0x70..=0x87 => super::key_label(binding.virtual_key),
        key => char::from(key as u8).to_ascii_lowercase().to_string(),
    };
    format!(
        "{}{}{}{key}",
        if binding.control { "CTRL+" } else { "" },
        if binding.alt { "ALT+" } else { "" },
        if binding.shift { "SHIFT+" } else { "" },
    )
}

fn registered(shortcuts: &[Shortcut]) -> [bool; SLOT_COUNT] {
    IDS.map(|id| {
        shortcuts
            .iter()
            .any(|shortcut| shortcut.id() == id && !shortcut.trigger_description().is_empty())
    })
}

async fn run(shortcuts: Vec<NewShortcut>, emit: &impl Fn(Event)) -> Result<()> {
    let connection = tokio::time::timeout(Duration::from_secs(5), async {
        zbus::connection::Builder::session()?.build().await
    })
    .await??;
    let portal = GlobalShortcuts::with_connection(connection.clone()).await?;
    let dbus = zbus::fdo::DBusProxy::new(&connection).await?;
    let owner_changes = dbus
        .receive_name_owner_changed_with_args(&[(0, "org.freedesktop.portal.Desktop")])
        .await?;
    let session = tokio::time::timeout(
        Duration::from_secs(5),
        portal.create_session(CreateSessionOptions::default()),
    )
    .await??;
    let bytes = zbus::zvariant::to_bytes(
        zbus::zvariant::serialized::Context::new_dbus(zbus::zvariant::LE, 0),
        &session,
    )?;
    let (session_path, _) = bytes.deserialize::<zbus::zvariant::OwnedObjectPath>()?;
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.freedesktop.portal.Desktop")?
        .interface("org.freedesktop.portal.GlobalShortcuts")?
        .path("/org/freedesktop/portal/desktop")?
        .build();
    // Keep press and release in D-Bus order even when both are already queued.
    let mut keys = zbus::MessageStream::for_match_rule(rule, &connection, Some(32)).await?;
    let closed = session.receive_closed().await?;
    let request = tokio::time::timeout(
        Duration::from_secs(120),
        portal.bind_shortcuts(&session, &shortcuts, None, BindShortcutsOptions::default()),
    )
    .await??;
    let response = request.response()?;
    let mut bound = registered(response.shortcuts());
    emit(Event::Bound(bound));
    tokio::pin!(closed, owner_changes);
    loop {
        let message = tokio::select! {
            // Loss of the session or its service must release Push-to-Talk.
            biased;
            _ = closed.next() => break,
            _ = owner_changes.next() => break,
            event = keys.next() => event.context("Global shortcuts portal disconnected")??,
        };
        let header = message.header();
        let down = match header.member().map(|member| member.as_str()) {
            Some("Activated") => true,
            Some("Deactivated") => false,
            Some("ShortcutsChanged") => {
                let changed: ShortcutsChanged = message.body().deserialize()?;
                if changed.session_handle().as_str() == session_path.as_str() {
                    bound = registered(changed.shortcuts());
                    emit(Event::Bound(bound));
                }
                continue;
            }
            _ => continue,
        };
        let (path, id, _, _): (
            zbus::zvariant::OwnedObjectPath,
            String,
            u64,
            std::collections::HashMap<String, zbus::zvariant::OwnedValue>,
        ) = message.body().deserialize()?;
        if path == session_path
            && let Some(slot) = IDS.iter().position(|name| *name == id)
            && bound[slot]
        {
            emit(Event::Key { slot, down });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portal_triggers_use_xdg_keyboard_names() {
        assert_eq!(
            trigger(Binding {
                virtual_key: 0x41,
                control: true,
                alt: true,
                shift: false
            }),
            "CTRL+ALT+a"
        );
        assert_eq!(
            trigger(Binding {
                virtual_key: 0x77,
                ..Binding::default()
            }),
            "F8"
        );
        assert_eq!(
            trigger(Binding {
                virtual_key: 0x20,
                ..Binding::default()
            }),
            "space"
        );
        assert_eq!(IDS[TALK], "push-to-talk");
    }
}
