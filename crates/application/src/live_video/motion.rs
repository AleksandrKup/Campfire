//! Window-local composition. All lengths are logical pixels, time is in seconds.

/// Dropping the handle detaches the visuals and their animations.
pub trait Layer {
    /// Update the position or modal veil without rasterizing the artwork again.
    fn place(&mut self, bounds: super::TileBounds, zoom: f32, opacity: f32) -> bool;
}

pub struct Sprite {
    /// Premultiplied BGRA, packed rows, two samples per logical pixel.
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub left: Curve,
    pub top: Curve,
    pub opacity: Curve,
    pub transform: Option<Transform>,
}

pub const DENSITY: f32 = 2.;

#[derive(Clone, Copy)]
pub enum Transform {
    Rotate { pivot: [f32; 2], degrees: Curve },
    Scale { pivot: [f32; 2], factor: Curve },
    ShearStretch { skew: Curve, height: Curve },
}

#[derive(Clone, Copy)]
pub enum Curve {
    Fixed(f32),
    Sine {
        mean: f32,
        amplitude: f32,
        radians_per_second: f32,
        phase: f32,
    },
    /// Linear movement with a wrap at the end of each cycle.
    Loop {
        start: f32,
        distance: f32,
        period: f32,
        progress: f32,
    },
}

impl Curve {
    fn range(self) -> (f32, f32) {
        match self {
            Self::Fixed(value) => (value, value),
            Self::Sine {
                mean, amplitude, ..
            } => (mean - amplitude.abs(), mean + amplitude.abs()),
            Self::Loop {
                start, distance, ..
            } => (start.min(start + distance), start.max(start + distance)),
        }
    }
}

impl Sprite {
    /// Conservative swept bounds. A sprite crossing two visible regions
    /// shares its bitmap but needs a visual in each region.
    pub fn intersects(&self, area: &super::TileBounds) -> bool {
        let (left, right) = self.left.range();
        let (top, bottom) = self.top.range();
        let width = self.width as f32 / DENSITY;
        let height = self.height as f32 / DENSITY;
        let margin = if self.transform.is_some() {
            width.hypot(height)
        } else {
            0.
        };
        right + width + margin > area.x
            && left - margin < area.x + area.width
            && bottom + height + margin > area.y
            && top - margin < area.y + area.height
    }
}
