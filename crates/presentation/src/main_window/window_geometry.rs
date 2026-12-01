use campfire_application::desktop::window_geometry::Geometry;
use iced::{Task, window};

#[cfg(windows)]
pub(super) type Native =
    std::sync::Arc<dyn campfire_application::desktop::window_geometry::NativePlacement>;

pub(super) fn initial_settings(
    defaults: window::Settings,
    #[cfg_attr(windows, allow(unused_variables))] saved: Option<Geometry>,
) -> window::Settings {
    #[cfg(not(windows))]
    if let Some(geometry) = saved {
        let [left, top, right, bottom] = geometry.normal_bounds;
        return window::Settings {
            size: iced::Size::new((right - left) as f32, (bottom - top) as f32),
            position: window::Position::Specific(iced::Point::new(left as f32, top as f32)),
            ..defaults
        };
    }
    defaults
}

pub(super) fn restore(
    id: window::Id,
    saved: Option<Geometry>,
    #[cfg(windows)] native: Native,
) -> Task<super::Message> {
    #[cfg(windows)]
    if let Some(saved) = saved {
        return window::run(id, move |window| {
            if let Ok(handle) = window.window_handle() {
                native.restore(handle.as_raw(), saved);
            }
        })
        .map(|()| super::Message::GeometryReady);
    }
    #[cfg(not(windows))]
    if saved.is_some_and(|geometry| geometry.maximized) {
        return window::maximize(id, true).chain(Task::done(super::Message::GeometryReady));
    }
    Task::done(super::Message::GeometryReady)
}

pub(super) fn capture(
    id: window::Id,
    #[cfg(windows)] native: Native,
    #[cfg(not(windows))] previous: Option<Geometry>,
) -> Task<Option<Geometry>> {
    window::mode(id).then(move |mode| {
        if mode != window::Mode::Windowed {
            return Task::done(None);
        }
        #[cfg(windows)]
        {
            let native = native.clone();
            window::run(id, move |window| {
                native.capture(window.window_handle().ok()?.as_raw())
            })
        }
        #[cfg(not(windows))]
        window::is_minimized(id).then(move |minimized| {
            if minimized == Some(true) {
                return Task::done(None);
            }
            window::is_maximized(id).then(move |maximized| {
                if maximized {
                    return Task::done(
                        previous.and_then(|geometry| Geometry::new(geometry.normal_bounds, true)),
                    );
                }
                window::position(id).then(move |position| {
                    window::size(id).map(move |size| {
                        let (left, top) = position.map_or_else(
                            || {
                                previous.map_or((0, 0), |geometry| {
                                    (geometry.normal_bounds[0], geometry.normal_bounds[1])
                                })
                            },
                            |point| (point.x.round() as i32, point.y.round() as i32),
                        );
                        Geometry::new(
                            [
                                left,
                                top,
                                left.saturating_add(size.width.round() as i32),
                                top.saturating_add(size.height.round() as i32),
                            ],
                            false,
                        )
                    })
                })
            })
        })
    })
}
