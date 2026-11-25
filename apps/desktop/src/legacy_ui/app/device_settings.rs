use super::Campfire;
use crate::localization::tr;
use campfire_application::{capture_catalog::CaptureJob, devices::DeviceCatalog};

impl Campfire {
    pub(super) fn refresh_audio_devices(&mut self) {
        if self.audio_device_scan.is_none() {
            match self.device_catalog.scan_audio() {
                Ok(scan) => self.audio_device_scan = Some(scan),
                Err(error) => self.status = error.to_string(),
            }
        }
    }

    pub(super) fn inspect_graphics_adapters(&mut self) {
        if self.graphics_adapter_scan.is_none() {
            match self.device_catalog.scan_graphics() {
                Ok(scan) => self.graphics_adapter_scan = Some(scan),
                Err(error) => {
                    self.graphics_diagnostics =
                        Some(Err(tr!(could_not_read_graphics_adapters, error = error)));
                }
            }
        }
    }

    pub(super) fn poll_device_queries(&mut self) {
        if let Some(scan) = &self.audio_device_scan {
            match scan.poll() {
                Ok(Some(devices)) => {
                    self.audio_devices = devices;
                    self.audio_device_scan = None;
                }
                Ok(None) => {}
                Err(error) => {
                    self.status = error.to_string();
                    self.audio_device_scan = None;
                }
            }
        }
        if let Some(scan) = &self.graphics_adapter_scan {
            match scan.poll() {
                Ok(Some(adapters)) => {
                    self.graphics_diagnostics = Some(Ok(adapters));
                    self.graphics_adapter_scan = None;
                }
                Ok(None) => {}
                Err(error) => {
                    self.graphics_diagnostics =
                        Some(Err(tr!(could_not_read_graphics_adapters, error = error)));
                    self.graphics_adapter_scan = None;
                }
            }
        }
    }
}
