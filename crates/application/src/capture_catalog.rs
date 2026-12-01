/// Screen-selection keys are opaque to the presentation layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScreenSource {
    Display(Option<String>),
    Window(String),
}

/// A local thumbnail, already converted to tightly packed RGBA8 by the adapter.
/// Live video frames use the separate presentation port.
pub struct PreviewFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Structured names for a capture picker. Window and application titles come from the OS.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceLabel {
    SystemPicker,
    Display {
        index: usize,
        width: u32,
        height: u32,
    },
    Window(String),
    AudioApplication {
        name: Option<String>,
        process: u32,
    },
}

pub type SourceList<Source> = Vec<(SourceLabel, Source)>;

/// A request whose result is produced outside the UI thread.
pub trait CaptureJob {
    type Output;
    type Error;

    fn poll(&self) -> Result<Option<Self::Output>, Self::Error>;
}

impl<Job: CaptureJob + ?Sized> CaptureJob for Box<Job> {
    type Output = Job::Output;
    type Error = Job::Error;

    fn poll(&self) -> Result<Option<Self::Output>, Self::Error> {
        (**self).poll()
    }
}

pub trait CaptureCatalog {
    type Source;
    type Error;
    type Listing: CaptureJob<Output = SourceList<Self::Source>, Error = Self::Error>;
    type Preview: CaptureJob<Error = Self::Error>;

    fn list_sources(&self) -> Result<Self::Listing, Self::Error>;
    fn supports_preview(&self, source: &Self::Source) -> bool;
    fn preview(&self, source: Self::Source) -> Result<Self::Preview, Self::Error>;
}

/// The chooser's current request. A new lookup replaces the previous one.
pub struct CaptureSources<Catalog: CaptureCatalog> {
    catalog: Catalog,
    listing: Option<Catalog::Listing>,
}

impl<Catalog: CaptureCatalog> CaptureSources<Catalog> {
    pub fn new(catalog: Catalog) -> Self {
        Self {
            catalog,
            listing: None,
        }
    }

    pub fn refresh(&mut self) -> Result<(), Catalog::Error> {
        self.cancel();
        self.listing = Some(self.catalog.list_sources()?);
        Ok(())
    }

    pub fn cancel(&mut self) {
        self.listing = None;
    }

    pub fn is_loading(&self) -> bool {
        self.listing.is_some()
    }

    pub fn poll(&mut self) -> Result<Option<SourceList<Catalog::Source>>, Catalog::Error> {
        let Some(listing) = &self.listing else {
            return Ok(None);
        };
        let result = listing.poll();
        if !matches!(result, Ok(None)) {
            self.listing = None;
        }
        result
    }

    pub fn supports_preview(&self, source: &Catalog::Source) -> bool {
        self.catalog.supports_preview(source)
    }

    pub fn preview(&self, source: Catalog::Source) -> Result<Catalog::Preview, Catalog::Error> {
        self.catalog.preview(source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::VecDeque, sync::mpsc};

    struct Listing(mpsc::Receiver<SourceList<u8>>);

    impl CaptureJob for Listing {
        type Output = SourceList<u8>;
        type Error = &'static str;

        fn poll(&self) -> Result<Option<Self::Output>, Self::Error> {
            match self.0.try_recv() {
                Ok(sources) => Ok(Some(sources)),
                Err(mpsc::TryRecvError::Empty) => Ok(None),
                Err(mpsc::TryRecvError::Disconnected) => Err("catalogue stopped"),
            }
        }
    }

    struct Catalog(RefCell<VecDeque<Listing>>);

    impl CaptureCatalog for Catalog {
        type Source = u8;
        type Error = &'static str;
        type Listing = Listing;
        type Preview = Listing;

        fn list_sources(&self) -> Result<Self::Listing, Self::Error> {
            self.0.borrow_mut().pop_front().ok_or("no pending job")
        }

        fn supports_preview(&self, _: &Self::Source) -> bool {
            false
        }

        fn preview(&self, _: Self::Source) -> Result<Self::Preview, Self::Error> {
            Err("preview unavailable")
        }
    }

    #[test]
    fn refreshing_and_cancelling_drop_old_listings() {
        let (first, first_result) = mpsc::channel();
        let (newest, newest_result) = mpsc::channel();
        let (cancelled, cancelled_result) = mpsc::channel();
        let mut sources = CaptureSources::new(Catalog(RefCell::new(VecDeque::from([
            Listing(first_result),
            Listing(newest_result),
            Listing(cancelled_result),
        ]))));
        sources.refresh().unwrap();
        assert!(sources.is_loading());
        assert_eq!(sources.poll(), Ok(None));
        sources.refresh().unwrap();
        assert!(first.send(vec![(SourceLabel::SystemPicker, 1)]).is_err());
        newest.send(vec![(SourceLabel::SystemPicker, 2)]).unwrap();
        assert_eq!(
            sources.poll(),
            Ok(Some(vec![(SourceLabel::SystemPicker, 2)]))
        );
        assert!(!sources.is_loading());
        sources.refresh().unwrap();
        sources.cancel();
        assert!(
            cancelled
                .send(vec![(SourceLabel::SystemPicker, 3)])
                .is_err()
        );
        assert_eq!(sources.poll(), Ok(None));
    }
}
