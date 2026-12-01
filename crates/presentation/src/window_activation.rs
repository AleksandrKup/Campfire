use campfire_application::activation::ActivationRequests;
use iced::{Subscription, Task, futures::stream, window};
use std::{
    hash::{Hash, Hasher},
    sync::Arc,
};

#[derive(Clone, Copy, Debug)]
pub(crate) enum WindowActivationEvent {
    Opened(window::Id),
    Requested,
}

#[derive(Clone)]
struct Requests(Arc<dyn ActivationRequests>);

impl Hash for Requests {
    fn hash<H: Hasher>(&self, hasher: &mut H) {
        Arc::as_ptr(&self.0).hash(hasher);
    }
}

type Attach = dyn Fn(&dyn window::Window) + Send + Sync;

#[derive(Clone)]
pub struct WindowActivation {
    requests: Requests,
    attach: Option<Arc<Attach>>,
}

impl WindowActivation {
    pub fn new(requests: impl ActivationRequests) -> Self {
        Self {
            requests: Requests(Arc::new(requests)),
            attach: None,
        }
    }

    pub fn with_attach(
        mut self,
        attach: impl Fn(&dyn window::Window) + Send + Sync + 'static,
    ) -> Self {
        self.attach = Some(Arc::new(attach));
        self
    }

    pub(crate) fn subscription(&self) -> Subscription<WindowActivationEvent> {
        Subscription::batch([
            window::open_events().map(WindowActivationEvent::Opened),
            Subscription::run_with(self.requests.clone(), |requests| {
                stream::unfold(requests.clone(), |requests| async {
                    requests.0.next_request().await?;
                    Some((WindowActivationEvent::Requested, requests))
                })
            }),
        ])
    }

    pub fn attach<Message: Send + 'static>(&self, id: window::Id) -> Task<Message> {
        self.attach.as_ref().map_or_else(Task::none, |attach| {
            let attach = attach.clone();
            window::run(id, move |window| attach(window)).discard()
        })
    }

    pub fn restore<Message: Send + 'static>(id: window::Id) -> Task<Message> {
        window::is_minimized(id).then(move |minimized| {
            if minimized == Some(true) {
                window::minimize(id, false).chain(window::gain_focus(id))
            } else {
                window::gain_focus(id)
            }
        })
    }
}
