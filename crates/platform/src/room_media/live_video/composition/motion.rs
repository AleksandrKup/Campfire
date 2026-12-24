//! DirectComposition advances the curves at composition time. The UI uploads
//! a small set of transparent sprites only when the layout changes.
mod surfaces;
use super::{TileBounds, WindowScene};
use anyhow::{Result, ensure};
use campfire_application::live_video::motion::{Curve, DENSITY, Layer, Sprite, Transform};
use std::{f32::consts::TAU, rc::Rc};
pub(super) use surfaces::Surfaces;
use windows::Win32::{Graphics::DirectComposition::*, UI::HiDpi::GetDpiForWindow};

#[derive(Clone, Copy, PartialEq)]
struct Placement {
    x: f32,
    y: f32,
    scale: f32,
    opacity: f32,
}

struct Decoration {
    scene: Rc<WindowScene>,
    visual: IDCompositionVisual,
    transform: IDCompositionScaleTransform,
    fade: IDCompositionEffectGroup,
    placement: Option<Placement>,
    _surfaces: Rc<Surfaces>,
}

impl Layer for Decoration {
    fn place(&mut self, bounds: TileBounds, zoom: f32, opacity: f32) -> bool {
        let pixels = unsafe { GetDpiForWindow(self.scene.window) } as f32 * zoom / 96.;
        let destination = Placement {
            x: bounds.x * pixels,
            y: bounds.y * pixels,
            scale: pixels / DENSITY,
            opacity,
        };
        if self.placement == Some(destination) {
            return true;
        }
        self.reposition(destination).is_ok()
    }
}

impl Decoration {
    fn reposition(&mut self, destination: Placement) -> Result<()> {
        ensure!(destination.scale > 0.);
        unsafe {
            self.visual.SetOffsetX2(destination.x)?;
            self.visual.SetOffsetY2(destination.y)?;
            self.transform.SetScaleX2(destination.scale)?;
            self.transform.SetScaleY2(destination.scale)?;
            self.fade.SetOpacity2(destination.opacity)?;
            if self.placement.is_none() {
                // With no reference, true puts this layer behind the other children.
                self.scene.root.AddVisual(&self.visual, true, None)?;
            }
            self.scene.device.Commit()?;
        }
        self.placement = Some(destination);
        Ok(())
    }
}

impl Drop for Decoration {
    fn drop(&mut self) {
        unsafe {
            let _ = self.scene.root.RemoveVisual(&self.visual);
            let _ = self.scene.device.Commit();
        }
    }
}

pub(super) fn attach(
    scene: &Rc<WindowScene>,
    regions: &[TileBounds],
    sprites: &[Sprite],
) -> Result<Box<dyn Layer>> {
    let device = &scene.device;
    let surfaces = Surfaces::shared(scene)?;
    unsafe {
        // The parent moves and scales every child together, including the
        // clipping rectangles. Upload each image once even across split clips.
        let visual = device.CreateVisual()?;
        let transform = device.CreateScaleTransform()?;
        // Keep screen-space placement separate from local scaling.
        let scaled = device.CreateVisual()?;
        scaled.SetTransform(&transform)?;
        visual.AddVisual(&scaled, false, None)?;
        let fade = device.CreateEffectGroup()?;
        visual.SetEffect(&fade)?;
        let mut clips = Vec::new();
        for area in regions {
            let region = device.CreateVisual()?;
            let clip = device.CreateRectangleClip()?;
            clip.SetLeft2(area.x * DENSITY)?;
            clip.SetTop2(area.y * DENSITY)?;
            clip.SetRight2((area.x + area.width) * DENSITY)?;
            clip.SetBottom2((area.y + area.height) * DENSITY)?;
            region.SetClip(&clip)?;
            scaled.AddVisual(&region, true, None)?;
            clips.push((area, region));
        }
        for sprite in sprites {
            let mut surface = None;
            for (area, region) in &clips {
                if sprite.intersects(area) {
                    let surface = match &surface {
                        Some(surface) => surface,
                        None => surface.insert(surfaces.upload(sprite)?),
                    };
                    let piece = make_visual(device, sprite, surface)?;
                    // Append in painter’s order so bright cores and logs cover the outer flames.
                    region.AddVisual(&piece, false, None)?;
                }
            }
        }
        Ok(Box::new(Decoration {
            scene: scene.clone(),
            visual,
            transform,
            fade,
            placement: None,
            _surfaces: surfaces,
        }))
    }
}

fn make_visual(
    device: &IDCompositionDevice,
    sprite: &Sprite,
    surface: &IDCompositionSurface,
) -> Result<IDCompositionVisual> {
    unsafe {
        let visual = device.CreateVisual()?;

        match sprite.left {
            Curve::Fixed(x) => visual.SetOffsetX2(x * DENSITY)?,
            motion => visual.SetOffsetX(&curve(device, motion, DENSITY)?)?,
        }
        match sprite.top {
            Curve::Fixed(y) => visual.SetOffsetY2(y * DENSITY)?,
            motion => visual.SetOffsetY(&curve(device, motion, DENSITY)?)?,
        }
        // Transform inside the sprite. Its moving origin must never be
        // rotated, sheared or scaled around the window origin.
        if let Some(motion) = sprite.transform {
            let art = device.CreateVisual()?;
            art.SetContent(surface)?;
            match motion {
                Transform::Rotate { pivot, degrees } => {
                    let transform = device.CreateRotateTransform()?;
                    transform.SetCenterX2(pivot[0] * DENSITY)?;
                    transform.SetCenterY2(pivot[1] * DENSITY)?;
                    transform.SetAngle(&curve(device, degrees, 1.)?)?;
                    art.SetTransform(&transform)?;
                }
                Transform::Scale { pivot, factor } => {
                    let transform = device.CreateScaleTransform()?;
                    transform.SetCenterX2(pivot[0] * DENSITY)?;
                    transform.SetCenterY2(pivot[1] * DENSITY)?;
                    let scale = curve(device, factor, 1.)?;
                    transform.SetScaleX(&scale)?;
                    transform.SetScaleY(&scale)?;
                    art.SetTransform(&transform)?;
                }
                Transform::ShearStretch { skew, height } => {
                    let transform = device.CreateMatrixTransform()?;
                    transform.SetMatrixElement2(0, 0, 1.)?;
                    transform.SetMatrixElement(1, 0, &curve(device, skew, 1.)?)?;
                    transform.SetMatrixElement(1, 1, &curve(device, height, 1.)?)?;
                    art.SetTransform(&transform)?;
                }
            }
            visual.AddVisual(&art, false, None)?;
        } else {
            visual.SetContent(surface)?;
        }
        if !matches!(sprite.opacity, Curve::Fixed(1.)) {
            let fade = device.CreateEffectGroup()?;
            fade.SetOpacity(&curve(device, sprite.opacity, 1.)?)?;
            visual.SetEffect(&fade)?;
        }
        Ok(visual)
    }
}

fn curve(
    device: &IDCompositionDevice,
    motion: Curve,
    units: f32,
) -> Result<IDCompositionAnimation> {
    unsafe {
        let curve = device.CreateAnimation()?;
        match motion {
            Curve::Fixed(value) => curve.AddCubic(0., value * units, 0., 0., 0.)?,
            Curve::Sine {
                mean,
                amplitude,
                radians_per_second,
                phase,
            } => curve.AddSinusoidal(
                0.,
                mean * units,
                amplitude * units,
                radians_per_second / TAU,
                phase.to_degrees().rem_euclid(360.),
            )?,
            Curve::Loop {
                start,
                distance,
                period,
                progress,
            } => {
                ensure!(period > 0. && (0.0..1.0).contains(&progress));
                let speed = units * distance / period;
                let remaining = f64::from(period) * (1. - f64::from(progress));
                curve.AddCubic(0., units * (start + progress * distance), speed, 0., 0.)?;
                curve.AddCubic(remaining, units * start, speed, 0., 0.)?;
                curve.AddRepeat(remaining + f64::from(period), f64::from(period))?;
            }
        }
        Ok(curve)
    }
}
