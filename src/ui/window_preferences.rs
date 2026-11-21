#[cfg(windows)]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
#[cfg(windows)]
use windows::Win32::{
    Foundation::{HWND, RECT},
    UI::WindowsAndMessaging::{
        GetWindowPlacement, IsIconic, SW_SHOWMAXIMIZED, SW_SHOWNORMAL, SetWindowPlacement,
        WINDOWPLACEMENT,
    },
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct WindowGeometry {
    #[serde(deserialize_with = "deserialize_normal_bounds")]
    normal_bounds: [i32; 4],
    maximized: bool,
}
impl WindowGeometry {
    fn is_valid(&self) -> bool {
        let [left, top, right, bottom] = self.normal_bounds.map(i64::from);
        self.normal_bounds
            .iter()
            .all(|coordinate| coordinate.unsigned_abs() < 1_000_000)
            && (100..=32_768).contains(&(right - left))
            && (100..=32_768).contains(&(bottom - top))
    }
}

fn deserialize_normal_bounds<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<[i32; 4], D::Error> {
    let bounds = <[i32; 4]>::deserialize(deserializer)?;
    if !(WindowGeometry {
        normal_bounds: bounds,
        maximized: false,
    })
    .is_valid()
    {
        return Err(serde::de::Error::custom("Недопустимая геометрия окна"));
    }
    Ok(bounds)
}

/// Windows stores the normal rectangle even while the window is maximized.
/// Reusing Get/SetWindowPlacement also preserves workspace coordinates and lets
/// Windows move a saved rectangle back onto an available monitor.
pub struct WindowPreferences {
    path: PathBuf,
    geometry: Option<WindowGeometry>,
    save_after: Option<Instant>,
    pending_mode: Option<bool>,
    recovery_notice: Option<String>,
}
impl WindowPreferences {
    pub fn load(settings_directory: &Path) -> anyhow::Result<Self> {
        let path = settings_directory.join("window.json");
        let loaded =
            crate::storage::load_json_recover::<Option<WindowGeometry>>(&path, |_| Ok(()))?;
        let geometry = loaded.value;
        let pending_mode = geometry.as_ref().map(|geometry| geometry.maximized);
        Ok(Self {
            path,
            geometry,
            save_after: None,
            pending_mode,
            recovery_notice: loaded.notice,
        })
    }
    pub fn take_notice(&mut self) -> Option<String> {
        self.recovery_notice.take()
    }
    #[cfg(windows)]
    pub fn restore(&self, window: &impl HasWindowHandle) {
        let (Some(geometry), Some(handle)) = (&self.geometry, native_handle(window)) else {
            return;
        };
        let [left, top, right, bottom] = geometry.normal_bounds;
        let placement = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            showCmd: if geometry.maximized {
                SW_SHOWMAXIMIZED.0
            } else {
                SW_SHOWNORMAL.0
            } as u32,
            rcNormalPosition: RECT {
                left,
                top,
                right,
                bottom,
            },
            ..Default::default()
        };
        // The handle belongs to this application and remains alive in the caller.
        if let Err(error) = unsafe { SetWindowPlacement(handle, &placement) } {
            eprintln!("window restore: {error}");
        }
    }
    pub fn is_maximized(&self) -> bool {
        self.geometry
            .as_ref()
            .is_some_and(|geometry| geometry.maximized)
    }
    /// Synchronize the saved mode with egui's viewport after native placement.
    pub fn restore_mode(&mut self, context: &eframe::egui::Context) -> bool {
        if let Some(maximized) = self.pending_mode.take() {
            #[cfg(target_os = "linux")]
            if let Some(geometry) = &self.geometry {
                let [left, top, right, bottom] = geometry.normal_bounds;
                context.send_viewport_cmd(eframe::egui::ViewportCommand::OuterPosition(
                    eframe::egui::pos2(left as f32, top as f32),
                ));
                context.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(
                    eframe::egui::vec2((right - left) as f32, (bottom - top) as f32),
                ));
            }
            context.send_viewport_cmd(eframe::egui::ViewportCommand::Maximized(maximized));
            true
        } else {
            false
        }
    }
    #[cfg(windows)]
    pub fn observe(&mut self, window: &impl HasWindowHandle, fullscreen: bool) {
        if !fullscreen && let Some(handle) = native_handle(window) {
            let mut placement = WINDOWPLACEMENT {
                length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            // Never replace the last visible state with a minimized rectangle.
            if !unsafe { IsIconic(handle) }.as_bool()
                && unsafe { GetWindowPlacement(handle, &mut placement) }.is_ok()
            {
                let bounds = placement.rcNormalPosition;
                let geometry = WindowGeometry {
                    normal_bounds: [bounds.left, bounds.top, bounds.right, bounds.bottom],
                    maximized: placement.showCmd == SW_SHOWMAXIMIZED.0 as u32,
                };
                self.record(geometry);
            }
        }
        self.flush_if_due();
    }

    #[cfg(target_os = "linux")]
    pub fn observe(&mut self, context: &eframe::egui::Context, fullscreen: bool) {
        if !fullscreen {
            let geometry = context.input(|input| {
                let viewport = input.viewport();
                if viewport.minimized == Some(true) {
                    return None;
                }
                let maximized = viewport.maximized.unwrap_or(false);
                if maximized {
                    let mut geometry = self.geometry.clone()?;
                    geometry.maximized = true;
                    return Some(geometry);
                }
                let inner = viewport.inner_rect?;
                let origin = viewport
                    .outer_rect
                    .map_or(eframe::egui::Pos2::ZERO, |rect| rect.min);
                Some(WindowGeometry {
                    normal_bounds: [
                        origin.x.round() as i32,
                        origin.y.round() as i32,
                        (origin.x + inner.width()).round() as i32,
                        (origin.y + inner.height()).round() as i32,
                    ],
                    maximized,
                })
            });
            if let Some(geometry) = geometry {
                self.record(geometry);
            }
        }
        self.flush_if_due();
    }

    fn record(&mut self, geometry: WindowGeometry) {
        if geometry.is_valid() && self.geometry.as_ref() != Some(&geometry) {
            self.geometry = Some(geometry);
            self.save_after = Some(Instant::now() + Duration::from_millis(500));
        }
    }

    fn flush_if_due(&mut self) {
        if self
            .save_after
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            self.flush();
        }
    }
    pub fn flush(&mut self) {
        if self.save_after.is_some()
            && let Some(geometry) = &self.geometry
        {
            match crate::storage::save_json(&self.path, geometry) {
                Ok(()) => self.save_after = None,
                Err(error) => {
                    eprintln!("window save: {error:#}");
                    self.save_after = Some(Instant::now() + Duration::from_secs(5));
                }
            }
        }
    }
}

#[cfg(windows)]
fn native_handle(window: &impl HasWindowHandle) -> Option<HWND> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut _)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_save_keeps_the_latest_geometry_for_retry_without_another_move() -> anyhow::Result<()>
    {
        let directory = crate::storage::DataPaths::initialize()?
            .settings
            .join(format!(
                "window-save-retry-{}",
                crate::networking::room::random_id()
            ));
        std::fs::create_dir(&directory)?;
        let mut preferences = WindowPreferences::load(&directory)?;
        let expected = WindowGeometry {
            normal_bounds: [-900, 60, -100, 680],
            maximized: true,
        };
        preferences.geometry = Some(expected.clone());
        preferences.save_after = Some(Instant::now());
        // A directory at the destination prevents only this fixture's replace.
        std::fs::create_dir(&preferences.path)?;
        preferences.flush();
        assert!(
            preferences
                .save_after
                .is_some_and(|retry| retry > Instant::now())
        );
        std::fs::remove_dir(&preferences.path)?;
        preferences.flush();
        assert_eq!(
            WindowPreferences::load(&directory)?.geometry,
            Some(expected)
        );
        assert!(preferences.save_after.is_none());
        std::fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[test]
    fn portable_geometry_roundtrip_and_corrupt_bounds() {
        let directory = crate::storage::test_fixture_root().join(format!(
            "window-test-{}",
            crate::networking::room::random_id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let geometry = WindowGeometry {
            normal_bounds: [-1400, 30, -200, 800],
            maximized: true,
        };
        assert!(geometry.is_valid());
        crate::storage::save_json(&directory.join("window.json"), &geometry).unwrap();
        assert_eq!(
            WindowPreferences::load(&directory).unwrap().geometry,
            Some(geometry)
        );
        std::fs::write(
            directory.join("window.json"),
            br#"{"normal_bounds":[-2147483648,0,2147483647,0],"maximized":false}"#,
        )
        .unwrap();
        let recovered = WindowPreferences::load(&directory).unwrap();
        assert!(recovered.geometry.is_some());
        assert!(recovered.recovery_notice.is_some());
        std::fs::remove_dir_all(directory).unwrap();
    }
}
