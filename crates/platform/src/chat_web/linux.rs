use anyhow::{Result, bail};
use campfire_application::chat::web::{PlayerLayout, WebLink};
use gtk::prelude::*;
use raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, WindowHandle, XlibWindowHandle,
};
use std::{cell::Cell, rc::Rc};
use webkit2gtk::{SettingsExt, WebViewExt};
use wry::{WebViewBuilderExtUnix, WebViewExtUnix};

pub(super) fn open_link(link: WebLink) -> Result<()> {
    gtk::gio::AppInfo::launch_default_for_uri(link.as_str(), None::<&gtk::gio::AppLaunchContext>)?;
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) enum Parent {
    X11(u32),
    Separate,
}
impl Parent {
    pub(super) fn bind(owner: WindowHandle<'_>) -> Result<(Self, PlayerLayout)> {
        gtk::init()?;
        let window = match owner.as_raw() {
            RawWindowHandle::Xlib(handle) => u32::try_from(handle.window)?,
            RawWindowHandle::Xcb(handle) => handle.window.get(),
            RawWindowHandle::Wayland(_) => {
                return Ok((Self::Separate, PlayerLayout::SeparateWindow));
            }
            _ => bail!("Unsupported window backend"),
        };
        // GTK may select Wayland even when Winit selected X11. Wry can only embed into the same X display.
        if gtk::gdk::Display::default()
            .is_some_and(|display| display.type_().name() == "GdkX11Display")
        {
            Ok((Self::X11(window), PlayerLayout::Embedded))
        } else {
            Ok((Self::Separate, PlayerLayout::SeparateWindow))
        }
    }
}

struct X11Parent(u32);
impl HasWindowHandle for X11Parent {
    fn window_handle(&self) -> std::result::Result<WindowHandle<'_>, HandleError> {
        // Xlib and XCB identify the same server window by its XID; Wry accepts Xlib handles.
        // Iced retains the parent until the player is dropped.
        Ok(unsafe {
            WindowHandle::borrow_raw(RawWindowHandle::Xlib(XlibWindowHandle::new(self.0.into())))
        })
    }
}

enum Hosting {
    Child(X11Parent),
    Window(gtk::Window),
}
pub(super) struct Host {
    hosting: Hosting,
    closed: Rc<Cell<bool>>,
}
impl Host {
    pub(super) fn new(parent: Parent) -> Result<Self> {
        gtk::init()?;
        let closed = Rc::new(Cell::new(false));
        let hosting = match parent {
            Parent::X11(window) => Hosting::Child(X11Parent(window)),
            Parent::Separate => {
                let window = gtk::Window::new(gtk::WindowType::Toplevel);
                window.set_title("Campfire · YouTube");
                window.set_default_size(780, 440);
                let signal = closed.clone();
                window.connect_destroy(move |_| signal.set(true));
                Hosting::Window(window)
            }
        };
        Ok(Self { hosting, closed })
    }

    pub(super) fn show(&self, builder: wry::WebViewBuilder<'_>, url: &str) -> Result<wry::WebView> {
        let view = match &self.hosting {
            Hosting::Child(parent) => builder.build_as_child(parent)?,
            Hosting::Window(window) => builder.build_gtk(window)?,
        };
        let native = view.webview();
        if let Some(settings) = WebViewExt::settings(&native) {
            settings.set_enable_webrtc(false);
            settings.set_enable_media_stream(false);
        }
        let close = self.closed.clone();
        native.connect_key_press_event(move |_, event| {
            if event.keyval() == gtk::gdk::keys::constants::Escape {
                close.set(true);
                return gtk::glib::Propagation::Stop;
            }
            gtk::glib::Propagation::Proceed
        });
        view.load_url(url)?;
        if let Hosting::Window(window) = &self.hosting {
            window.show_all();
            window.present();
        }
        Ok(view)
    }

    pub(super) fn poll(&self) -> Result<bool> {
        for _ in 0..32 {
            if !gtk::events_pending() {
                break;
            }
            gtk::main_iteration_do(false);
        }
        Ok(!self.closed.get())
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        if let Hosting::Window(window) = &self.hosting {
            window.close();
        }
    }
}
