#[cfg(test)]
use super::reconnect_fixture;
use iroh::{
    Endpoint, EndpointId,
    address_lookup::{
        AddressLookup, AddressLookupBuilder, AddressLookupBuilderError, EndpointData, Error, Item,
    },
};
use n0_future::{Stream, boxed::BoxStream};
use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};

// Leave room for staggered DNS requests and slow HTTP responses, while staying
// below the room's 15-second transport budget. A hung resolver must eventually
// release iroh's merged stream so the next dial can look up a changed address.
pub(crate) const RESOLVE_DEADLINE: Duration = Duration::from_secs(10);

#[derive(Debug)]
pub(crate) struct BoundedLookupBuilder<Builder> {
    inner: Builder,
    #[cfg(test)]
    resolver: Option<reconnect_fixture::Resolver>,
}

impl<Builder> BoundedLookupBuilder<Builder> {
    pub(crate) fn new(inner: Builder) -> Self {
        Self {
            inner,
            #[cfg(test)]
            resolver: None,
        }
    }

    #[cfg(test)]
    pub(super) fn trace_resolver(mut self, resolver: reconnect_fixture::Resolver) -> Self {
        self.resolver = Some(resolver);
        self
    }
}

impl<Builder: AddressLookupBuilder> AddressLookupBuilder for BoundedLookupBuilder<Builder> {
    fn into_address_lookup(
        self,
        endpoint: &Endpoint,
    ) -> Result<impl AddressLookup, AddressLookupBuilderError> {
        let lookup =
            BoundedLookup::new(self.inner.into_address_lookup(endpoint)?, RESOLVE_DEADLINE);
        #[cfg(test)]
        let lookup = BoundedLookup {
            trace: self.resolver.map(|resolver| (endpoint.id(), resolver)),
            ..lookup
        };
        Ok(lookup)
    }
}

#[derive(Debug)]
pub(crate) struct BoundedLookup<Lookup> {
    inner: Lookup,
    deadline: Duration,
    #[cfg(test)]
    trace: Option<(EndpointId, reconnect_fixture::Resolver)>,
}

impl<Lookup> BoundedLookup<Lookup> {
    pub(crate) fn new(inner: Lookup, deadline: Duration) -> Self {
        Self {
            inner,
            deadline,
            #[cfg(test)]
            trace: None,
        }
    }
}

impl<Lookup: AddressLookup> AddressLookup for BoundedLookup<Lookup> {
    fn publish(&self, data: &EndpointData) {
        self.inner.publish(data);
    }

    fn resolve(&self, endpoint: EndpointId) -> Option<BoxStream<Result<Item, Error>>> {
        let inner = self.inner.resolve(endpoint)?;
        Some(Box::pin(ResolveStream {
            inner: Some(inner),
            deadline: Box::pin(tokio::time::sleep(self.deadline)),
            #[cfg(test)]
            trace: self.trace.and_then(|(local, resolver)| {
                reconnect_fixture::Lookup::start(local, endpoint, resolver)
            }),
        }))
    }
}

struct ResolveStream {
    inner: Option<BoxStream<Result<Item, Error>>>,
    deadline: Pin<Box<tokio::time::Sleep>>,
    #[cfg(test)]
    trace: Option<reconnect_fixture::Lookup<'static>>,
}

impl Stream for ResolveStream {
    type Item = Result<Item, Error>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.inner.is_none() {
            return Poll::Ready(None);
        }
        if self.deadline.as_mut().poll(context).is_ready() {
            // Drop the pending HTTP/DNS work before emitting the terminal
            // error. Ending this service allows iroh's merged lookup to finish.
            self.inner.take();
            #[cfg(test)]
            if let Some(trace) = self.trace.take() {
                trace.finish(true);
            }
            return Poll::Ready(Some(Err(Error::from_err(
                "campfire-lookup-deadline",
                std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "Address lookup service deadline elapsed",
                ),
            ))));
        }
        match self.inner.as_mut().unwrap().as_mut().poll_next(context) {
            Poll::Ready(None) => {
                self.inner.take();
                #[cfg(test)]
                if let Some(trace) = self.trace.take() {
                    trace.finish(false);
                }
                Poll::Ready(None)
            }
            result => {
                #[cfg(test)]
                if let (Some(trace), Poll::Ready(Some(item))) = (&self.trace, &result) {
                    match item {
                        Ok(item) => trace.result(&item.to_endpoint_addr()),
                        Err(_) => trace.error(),
                    }
                }
                result
            }
        }
    }
}

#[cfg(test)]
mod tests;
