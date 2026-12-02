//! Keep the X11 overlay within one monitor, including after a monitor is unplugged.
//! Wayland controls window placement itself; the presentation still caps its height.
use raw_window_handle::RawWindowHandle;
use x11rb::{
    connection::Connection,
    protocol::{
        randr::ConnectionExt as _,
        xproto::{AtomEnum, ConfigureWindowAux, ConnectionExt as _, KeyButMask, Window},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Bounds {
    left: i32,
    top: i32,
    width: i32,
    height: i32,
}

impl Bounds {
    fn right(self) -> i32 {
        self.left + self.width
    }
    fn bottom(self) -> i32 {
        self.top + self.height
    }

    fn intersection(self, other: Self) -> Option<Self> {
        let left = self.left.max(other.left);
        let top = self.top.max(other.top);
        let width = self.right().min(other.right()) - left;
        let height = self.bottom().min(other.bottom()) - top;
        (width > 0 && height > 0).then_some(Self {
            left,
            top,
            width,
            height,
        })
    }

    fn distance(self, window: Self) -> i64 {
        let horizontal = (self.left - window.right())
            .max(window.left - self.right())
            .max(0);
        let vertical = (self.top - window.bottom())
            .max(window.top - self.bottom())
            .max(0);
        i64::from(horizontal).pow(2) + i64::from(vertical).pow(2)
    }

    fn clamp(self, window: Self) -> (i32, i32) {
        (
            window
                .left
                .clamp(self.left, (self.right() - window.width).max(self.left)),
            window
                .top
                .clamp(self.top, (self.bottom() - window.height).max(self.top)),
        )
    }
}

fn nearest_monitor(window: Bounds, monitors: &[Bounds]) -> Option<Bounds> {
    monitors.iter().copied().max_by_key(|monitor| {
        let overlap = monitor
            .intersection(window)
            .map_or(0, |area| i64::from(area.width) * i64::from(area.height));
        (overlap, -monitor.distance(window))
    })
}

/// Height is in physical pixels; Iced converts it using the owning window's DPI.
pub(super) fn prepare(handle: RawWindowHandle) -> anyhow::Result<Option<f32>> {
    let window = match handle {
        RawWindowHandle::Xlib(handle) => u32::try_from(handle.window)?,
        RawWindowHandle::Xcb(handle) => handle.window.get(),
        _ => return Ok(None),
    };
    let (connection, _) = x11rb::connect(None)?;
    constrain(&connection, window).map(Some)
}

fn constrain(connection: &impl Connection, window: Window) -> anyhow::Result<f32> {
    let geometry = connection.get_geometry(window)?.reply()?;
    let root = geometry.root;
    let position = connection
        .translate_coordinates(window, root, 0, 0)?
        .reply()?;
    let bounds = Bounds {
        left: i32::from(position.dst_x),
        top: i32::from(position.dst_y),
        width: i32::from(geometry.width),
        height: i32::from(geometry.height),
    };
    let monitors = monitors(connection, root);
    let monitor = if let Some(monitor) = nearest_monitor(bounds, &monitors) {
        monitor
    } else {
        let root_geometry = connection.get_geometry(root)?.reply()?;
        Bounds {
            left: 0,
            top: 0,
            width: i32::from(root_geometry.width),
            height: i32::from(root_geometry.height),
        }
    };
    // EWMH work area is per desktop, not per monitor: intersect it with the chosen monitor.
    let area = work_area(connection, root)
        .and_then(|area| monitor.intersection(area))
        .unwrap_or(monitor);
    let (left, top) = area.clamp(bounds);
    // Do not pull a window back while the user is dragging it between monitors.
    let dragging = connection
        .query_pointer(root)?
        .reply()?
        .mask
        .contains(KeyButMask::BUTTON1);
    if !dragging && (left, top) != (bounds.left, bounds.top) {
        connection
            .configure_window(window, &ConfigureWindowAux::new().x(left).y(top))?
            .check()?;
        connection.flush()?;
    }
    Ok(area.height as f32)
}

fn monitors(connection: &impl Connection, root: Window) -> Vec<Bounds> {
    if let Some(reply) = connection
        .randr_get_monitors(root, true)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
    {
        let monitors: Vec<_> = reply
            .monitors
            .into_iter()
            .filter(|monitor| monitor.width > 0 && monitor.height > 0)
            .map(|monitor| Bounds {
                left: i32::from(monitor.x),
                top: i32::from(monitor.y),
                width: i32::from(monitor.width),
                height: i32::from(monitor.height),
            })
            .collect();
        if !monitors.is_empty() {
            return monitors;
        }
    }
    // RandR 1.2/1.3 servers do not implement GetMonitors; use active CRTCs there.
    let Some(resources) = connection
        .randr_get_screen_resources_current(root)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
    else {
        return Vec::new();
    };
    resources
        .crtcs
        .into_iter()
        .filter_map(|crtc| {
            let output = connection
                .randr_get_crtc_info(crtc, resources.config_timestamp)
                .ok()?
                .reply()
                .ok()?;
            (output.width > 0 && output.height > 0).then_some(Bounds {
                left: i32::from(output.x),
                top: i32::from(output.y),
                width: i32::from(output.width),
                height: i32::from(output.height),
            })
        })
        .collect()
}

fn cardinals(
    connection: &impl Connection,
    window: Window,
    name: &[u8],
    maximum: u32,
) -> Option<Vec<u32>> {
    let atom = connection.intern_atom(true, name).ok()?.reply().ok()?.atom;
    if atom == 0 {
        return None;
    }
    let reply = connection
        .get_property(false, window, atom, AtomEnum::CARDINAL, 0, maximum)
        .ok()?
        .reply()
        .ok()?;
    Some(reply.value32()?.collect())
}

fn work_area(connection: &impl Connection, root: Window) -> Option<Bounds> {
    let desktop = cardinals(connection, root, b"_NET_CURRENT_DESKTOP", 1)?
        .first()
        .copied()? as usize;
    // Bound a malformed WM property; no allocation depends on a peer-controlled value.
    if desktop >= 256 {
        return None;
    }
    let values = cardinals(connection, root, b"_NET_WORKAREA", 1024)?;
    let area = values.get(desktop.checked_mul(4)?..desktop.checked_mul(4)?.checked_add(4)?)?;
    let width = i32::try_from(area[2]).ok()?;
    let height = i32::try_from(area[3]).ok()?;
    let left = area[0] as i32;
    let top = area[1] as i32;
    // Treat absurd coordinates as an unavailable hint instead of overflowing geometry.
    (width > 0
        && height > 0
        && width <= 1_000_000
        && height <= 1_000_000
        && left.unsigned_abs() < 1_000_000
        && top.unsigned_abs() < 1_000_000)
        .then_some(Bounds {
            left,
            top,
            width,
            height,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_selects_one_monitor_and_keeps_positions_inside_it() {
        let left = Bounds {
            left: -1920,
            top: 0,
            width: 1920,
            height: 1080,
        };
        let right = Bounds {
            left: 0,
            top: 0,
            width: 2560,
            height: 1440,
        };
        let window = Bounds {
            left: -1900,
            top: 900,
            width: 284,
            height: 400,
        };
        assert_eq!(nearest_monitor(window, &[left, right]), Some(left));
        assert_eq!(left.clamp(window), (-1900, 680));
        let inside = Bounds {
            left: 500,
            top: 400,
            ..window
        };
        assert_eq!(right.clamp(inside), (500, 400));
        let disconnected = Bounds {
            left: 3000,
            top: -400,
            ..window
        };
        assert_eq!(nearest_monitor(disconnected, &[left, right]), Some(right));
        assert_eq!(right.clamp(disconnected), (2276, 0));
        let tall = Bounds {
            height: 2000,
            ..window
        };
        assert_eq!(left.clamp(tall).1, 0);
        let work = Bounds {
            top: 30,
            height: 1010,
            ..left
        };
        assert_eq!(left.intersection(work), Some(work));
        assert_eq!(work.clamp(window), (-1900, 640));
    }

    #[test]
    #[ignore = "Creates its own window on an isolated Xvfb desktop; never run on a user's desktop"]
    fn x11_overlay_clamps_own_window_and_preserves_a_manual_position() {
        use x11rb::protocol::xproto::{CreateWindowAux, WindowClass};
        let (connection, screen) = x11rb::connect(None).unwrap();
        let root = connection.setup().roots[screen].root;
        let window = connection.generate_id().unwrap();
        connection
            .create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                window,
                root,
                -800,
                -500,
                284,
                180,
                0,
                WindowClass::INPUT_OUTPUT,
                0,
                &CreateWindowAux::new().override_redirect(1),
            )
            .unwrap()
            .check()
            .unwrap();
        let height = constrain(&connection, window).unwrap();
        assert!(height >= 180.0);
        let position = connection
            .translate_coordinates(window, root, 0, 0)
            .unwrap()
            .reply()
            .unwrap();
        assert_eq!((position.dst_x, position.dst_y), (0, 0));
        connection
            .configure_window(window, &ConfigureWindowAux::new().x(120).y(100))
            .unwrap()
            .check()
            .unwrap();
        constrain(&connection, window).unwrap();
        let position = connection
            .translate_coordinates(window, root, 0, 0)
            .unwrap()
            .reply()
            .unwrap();
        assert_eq!((position.dst_x, position.dst_y), (120, 100));
        connection.destroy_window(window).unwrap().check().unwrap();
    }
}
