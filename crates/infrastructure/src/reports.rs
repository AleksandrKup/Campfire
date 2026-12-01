//! Export the immutable build reports supplied by the executable.

#[cfg(test)]
mod diagnostics;
mod licenses;
mod provenance;

pub use licenses::license_catalog;
pub use provenance::build_information;

use anyhow::{Context, Result};
use campfire_application::build_information::{ExportError, Report, ReportExporter};
use std::{fs, io::Write, path::PathBuf, sync::Arc};

#[derive(Clone)]
pub struct ReportExport {
    settings: PathBuf,
    build_manifest: &'static str,
    license_catalog: &'static str,
}

impl ReportExport {
    /// Export the executable's manifest and the target-specific embedded license catalog.
    pub fn bundled(settings: PathBuf, build_manifest: &'static str) -> Self {
        Self::new(settings, build_manifest, licenses::EMBEDDED)
    }

    pub fn new(
        settings: PathBuf,
        build_manifest: &'static str,
        license_catalog: &'static str,
    ) -> Self {
        Self {
            settings,
            build_manifest,
            license_catalog,
        }
    }

    /// Save a new report in this profile's diagnostics directory.
    pub fn save(&self, report: Report) -> Result<PathBuf> {
        let (name, data) = match report {
            Report::BuildInformation => ("campfire-build", self.build_manifest),
            Report::LicenseNotices => ("campfire-licenses", self.license_catalog),
        };
        let directory = self.settings.join("Diagnostics");
        fs::create_dir_all(&directory).context("Не удалось создать папку диагностики")?;
        let path = directory.join(format!("{name}-{}.json", crate::random_id()));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        let result = file
            .write_all(data.as_bytes())
            .and_then(|()| file.sync_all());
        drop(file);
        if let Err(error) = result {
            fs::remove_file(&path).context("Не удалось убрать незавершённый отчёт")?;
            return Err(error.into());
        }
        Ok(path)
    }
}

impl ReportExporter for ReportExport {
    fn export(
        &self,
        report: Report,
    ) -> impl Future<Output = Result<PathBuf, ExportError>> + Send + 'static {
        let exporter = self.clone();
        async move {
            tokio::task::spawn_blocking(move || exporter.save(report))
                .await
                .map_err(|error| ExportError::WorkerStopped(Arc::new(error)))
                .and_then(|result| {
                    result.map_err(|error| {
                        ExportError::Write(Arc::from(error.into_boxed_dyn_error()))
                    })
                })
                .inspect_err(|error| eprintln!("report export: {error}"))
        }
    }
}
