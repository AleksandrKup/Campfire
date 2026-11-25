//! Read model and report export port for build provenance.

use std::{error::Error, fmt, future::Future, path::PathBuf, sync::Arc};

/// Metadata and package inventory displayed from the embedded report.
pub struct BuildInformation {
    pub version: String,
    pub revision: Option<String>,
    pub modified_checkout: Option<bool>,
    pub compiler: String,
    pub target: String,
    pub profile: String,
    pub packages: Vec<BuildPackage>,
}

/// Name and version as recorded in the build dependency lockfile.
pub struct BuildPackage {
    pub name: String,
    pub version: String,
}

/// Save the original report in the active portable profile.
pub trait ReportExporter {
    fn export(
        &self,
        report: Report,
    ) -> impl Future<Output = Result<PathBuf, ExportError>> + Send + 'static;
}

#[derive(Clone, Copy)]
pub enum Report {
    BuildInformation,
    LicenseNotices,
}

#[derive(Clone, Debug)]
pub enum ExportError {
    Write(Arc<dyn Error + Send + Sync>),
    WorkerStopped(Arc<dyn Error + Send + Sync>),
}

impl fmt::Display for ExportError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Write(error) => write!(formatter, "Could not save report: {error}"),
            Self::WorkerStopped(error) => write!(formatter, "Report task stopped: {error}"),
        }
    }
}

impl Error for ExportError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Write(error) | Self::WorkerStopped(error) => Some(error.as_ref()),
        }
    }
}
