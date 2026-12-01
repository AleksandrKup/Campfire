//! Dispatch platform resume notifications to the existing room and contact actors.

#[cfg(feature = "test-support")]
use anyhow::Result;
use campfire_application::session::{CommandSink, QueueUnavailable};
pub(crate) use campfire_infrastructure::network_resume::Monitor;
use campfire_infrastructure::network_resume::Service;
#[cfg(feature = "test-support")]
use std::time::Duration;

pub(crate) fn forward_pending(
    monitor: &Monitor,
    contacts: &dyn CommandSink<crate::contacts::Command>,
    room: Option<&dyn CommandSink<crate::room::Command>>,
) {
    let pending = monitor.take_pending();
    if pending.contacts
        && matches!(
            contacts.try_send(crate::contacts::Command::NetworkChanged),
            Err(QueueUnavailable::Full)
        )
    {
        monitor.retry(Service::Contacts);
    }
    if pending.room
        && let Some(room) = room
        && matches!(
            room.try_send(crate::room::Command::NetworkChanged),
            Err(QueueUnavailable::Full)
        )
    {
        monitor.retry(Service::Room);
    }
}
#[cfg(feature = "test-support")]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn resume_coalesces_notifications_and_retries_only_the_full_service_queue()
    -> Result<()> {
        use crate::{contacts::Command as ContactCommand, room::Command as RoomCommand};
        let (wake, wake_requests) = std::sync::mpsc::channel();
        let monitor = Monitor::new(move |delay| {
            let _ = wake.send(delay);
        })?;
        let (contacts, mut contact_events) = tokio::sync::mpsc::channel(1);
        let (room, mut room_events) = tokio::sync::mpsc::channel(1);
        assert!(
            contacts
                .try_send(ContactCommand::Friends(Vec::new()))
                .is_ok()
        );
        #[cfg(windows)]
        {
            monitor.simulate_suspend();
            let pending = monitor.take_pending();
            assert!(!pending.room && !pending.contacts);
        }
        monitor.simulate_resume();
        monitor.simulate_resume();
        #[cfg(windows)]
        assert_eq!(wake_requests.try_recv()?, Duration::ZERO);
        forward_pending(
            &monitor,
            &crate::session::Queue(&contacts),
            Some(&crate::session::Queue(&room)),
        );
        assert_eq!(
            wake_requests
                .try_iter()
                .filter(|delay| *delay > Duration::ZERO)
                .collect::<Vec<_>>(),
            [Duration::from_millis(100)]
        );
        assert!(matches!(
            room_events.try_recv(),
            Ok(RoomCommand::NetworkChanged)
        ));
        assert!(matches!(
            contact_events.try_recv(),
            Ok(ContactCommand::Friends(_))
        ));
        forward_pending(
            &monitor,
            &crate::session::Queue(&contacts),
            Some(&crate::session::Queue(&room)),
        );
        assert!(matches!(
            contact_events.try_recv(),
            Ok(ContactCommand::NetworkChanged)
        ));
        assert!(room_events.try_recv().is_err());
        forward_pending(
            &monitor,
            &crate::session::Queue(&contacts),
            Some(&crate::session::Queue(&room)),
        );
        assert!(contact_events.try_recv().is_err() && room_events.try_recv().is_err());
        assert!(
            wake_requests
                .try_iter()
                .all(|delay| delay == Duration::ZERO)
        );
        #[cfg(windows)]
        monitor.verify_release_after_drop();
        Ok(())
    }
}

#[cfg(all(windows, feature = "test-support"))]
pub(crate) fn repeated_resume_subscriptions_release_native_handles() -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    use std::time::Duration;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
    let count = || -> Result<u32> {
        let mut handles = 0;
        unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut handles) }?;
        Ok(handles)
    };
    for _ in 0..8 {
        drop(Monitor::new(|_| {})?);
    }
    std::thread::sleep(Duration::from_millis(100));
    let before = count()?;
    for _ in 0..64 {
        drop(Monitor::new(|_| {})?);
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    let mut after = count()?;
    while after > before.saturating_add(2) && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
        after = count()?;
    }
    println!("Power notification handles before={before}, after={after}");
    anyhow::ensure!(
        after <= before.saturating_add(2),
        "Уведомления питания удерживают дескрипторы"
    );
    Ok(())
}
