use std::{future::Future, pin::Pin};

pub type NextActivation<'listener> = Pin<Box<dyn Future<Output = Option<()>> + Send + 'listener>>;

/// Requests from subsequent launches in the same desktop session.
pub trait ActivationRequests: Send + Sync + 'static {
    fn next_request(&self) -> NextActivation<'_>;
}
