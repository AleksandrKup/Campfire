use eframe::egui;

#[derive(Clone, Copy)]
pub(super) struct Monitor {
    bounds: egui::Rect,
    scale: f32,
}

pub(super) fn monitors(frame: &eframe::Frame) -> Vec<Monitor> {
    let Some(window) = frame.winit_window() else {
        return Vec::new();
    };
    window
        .available_monitors()
        .map(|monitor| {
            let position = monitor.position();
            let size = monitor.size();
            let bounds = egui::Rect::from_min_size(
                egui::pos2(position.x as f32, position.y as f32),
                egui::vec2(size.width as f32, size.height as f32),
            );
            #[cfg(windows)]
            let bounds = super::native::work_area(bounds);
            Monitor {
                bounds,
                scale: monitor.scale_factor() as f32,
            }
        })
        .filter(|monitor| monitor.bounds.is_positive())
        .collect()
}

pub(super) fn nearest(monitors: &[Monitor], requested_pixels: egui::Pos2) -> Option<Monitor> {
    monitors.iter().copied().min_by(|left, right| {
        let distance = |monitor: &Monitor| {
            monitor
                .bounds
                .clamp(requested_pixels)
                .distance_sq(requested_pixels)
        };
        distance(left).total_cmp(&distance(right))
    })
}

impl Monitor {
    pub(super) fn available(self, zoom: f32) -> egui::Vec2 {
        self.bounds.size() / (self.scale * zoom)
    }

    pub(super) fn clamp_origin(
        self,
        requested_pixels: egui::Pos2,
        size: egui::Vec2,
        zoom: f32,
    ) -> egui::Pos2 {
        let max = self.bounds.max - size * (self.scale * zoom);
        egui::Rect::from_min_max(self.bounds.min, max.max(self.bounds.min)).clamp(requested_pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_the_whole_overlay_and_recovers_a_removed_monitor() {
        let primary = Monitor {
            bounds: egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1280.0, 680.0)),
            scale: 1.0,
        };
        let left = Monitor {
            bounds: egui::Rect::from_min_max(egui::pos2(-1920.0, 0.0), egui::pos2(0.0, 1040.0)),
            scale: 1.25,
        };
        let saved = egui::pos2(-290.0, 930.0);
        let size = egui::vec2(284.0, 600.0);
        let selected = nearest(&[primary, left], saved).unwrap();
        assert_eq!(selected.available(1.0), egui::vec2(1536.0, 832.0));
        assert_eq!(
            selected.clamp_origin(saved, size, 1.0),
            egui::pos2(-355.0, 290.0)
        );
        let selected = nearest(&[primary], saved).unwrap();
        assert_eq!(
            selected.clamp_origin(saved, size, 1.0),
            egui::pos2(0.0, 80.0)
        );
    }
}
