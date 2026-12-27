//! DirectComposition advances the curves at composition time. The UI uploads
//! a small set of transparent sprites only when the layout changes.
mod surfaces;
use super::{TileBounds, WindowScene};
use anyhow::{Result, ensure};
use campfire_application::live_video::motion::{
    Curve, DENSITY, Layer, Sprite, SweptBounds, Transform,
};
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
    scaled: IDCompositionVisual,
    transform: IDCompositionScaleTransform,
    fade: IDCompositionEffectGroup,
    placement: Option<Placement>,
    _surfaces: Rc<Surfaces>,
    artwork: Vec<Artwork>,
    clips: Vec<Clip>,
    clips_changed: bool,
}

struct Clip {
    area: Option<TileBounds>,
    region: IDCompositionVisual,
    rectangle: IDCompositionRectangleClip,
    pieces: Vec<Option<IDCompositionVisual>>,
}

// Each split region needs its own visual, but all pieces of a sprite can
// reference the same surface and the same running transforms and effect.
struct Artwork {
    bounds: SweptBounds,
    surface: IDCompositionSurface,
    position: IDCompositionTranslateTransform,
    transform: Option<IDCompositionTransform>,
    fade: Option<IDCompositionEffectGroup>,
}

impl Layer for Decoration {
    fn reclip(&mut self, regions: &[TileBounds]) -> bool {
        self.update_clips(regions).is_ok()
    }

    fn place(&mut self, bounds: TileBounds, zoom: f32, opacity: f32) -> bool {
        let pixels = unsafe { GetDpiForWindow(self.scene.window) } as f32 * zoom / 96.;
        let destination = Placement {
            x: bounds.x * pixels,
            y: bounds.y * pixels,
            scale: pixels / DENSITY,
            opacity,
        };
        if self.placement == Some(destination) {
            return !std::mem::take(&mut self.clips_changed)
                || unsafe { self.scene.device.Commit() }.is_ok();
        }
        self.reposition(destination).is_ok()
    }
}

impl Decoration {
    fn update_clips(&mut self, regions: &[TileBounds]) -> Result<()> {
        let device = &self.scene.device;
        unsafe {
            let keep = regions.len().min(self.clips.len());
            for clip in self.clips.drain(keep..) {
                self.scaled.RemoveVisual(&clip.region)?;
            }
            for (index, &area) in regions.iter().enumerate() {
                if index == self.clips.len() {
                    let region = device.CreateVisual()?;
                    let rectangle = device.CreateRectangleClip()?;
                    region.SetClip(&rectangle)?;
                    self.scaled.AddVisual(&region, true, None)?;
                    self.clips.push(Clip {
                        area: None,
                        region,
                        rectangle,
                        pieces: vec![None; self.artwork.len()],
                    });
                }
                let clip = &mut self.clips[index];
                if clip.area == Some(area) {
                    continue;
                }
                clip.rectangle.SetLeft2(area.x * DENSITY)?;
                clip.rectangle.SetTop2(area.y * DENSITY)?;
                clip.rectangle.SetRight2((area.x + area.width) * DENSITY)?;
                clip.rectangle
                    .SetBottom2((area.y + area.height) * DENSITY)?;
                clip.area = Some(area);
                // Retain at most one visual per sprite in this clip, even as the
                // edge sweeps back and forth. DirectComposition clips it for us.
                let mut previous = None;
                for (piece, artwork) in clip.pieces.iter_mut().zip(&self.artwork) {
                    if piece.is_none() && artwork.bounds.intersects(&area) {
                        let visual = artwork.visual(device)?;
                        // Insert immediately above the previous sprite, even if
                        // this one has only just become visible in the region.
                        clip.region.AddVisual(&visual, true, previous)?;
                        *piece = Some(visual);
                    }
                    if let Some(visual) = piece.as_ref() {
                        previous = Some(visual);
                    }
                }
            }
        }
        // Commit together with any simultaneous DPI, position or veil change.
        self.clips_changed = true;
        Ok(())
    }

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
        self.clips_changed = false;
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
        // Start all curves together, including sprites initially hidden by a
        // dialog. Only their per-region visuals need to be attached lazily.
        let artwork = sprites
            .iter()
            .map(|sprite| prepare(device, sprite, surfaces.upload(sprite)?))
            .collect::<Result<Vec<_>>>()?;
        let mut layer = Decoration {
            scene: scene.clone(),
            visual,
            scaled,
            transform,
            fade,
            placement: None,
            _surfaces: surfaces,
            artwork,
            clips: Vec::new(),
            clips_changed: false,
        };
        layer.update_clips(regions)?;
        Ok(Box::new(layer))
    }
}

impl Artwork {
    fn visual(&self, device: &IDCompositionDevice) -> Result<IDCompositionVisual> {
        unsafe {
            let visual = device.CreateVisual()?;
            visual.SetTransform(&self.position)?;
            if let Some(transform) = &self.transform {
                let art = device.CreateVisual()?;
                art.SetContent(&self.surface)?;
                art.SetTransform(transform)?;
                visual.AddVisual(&art, false, None)?;
            } else {
                visual.SetContent(&self.surface)?;
            }
            if let Some(fade) = &self.fade {
                visual.SetEffect(fade)?;
            }
            Ok(visual)
        }
    }
}

fn prepare(
    device: &IDCompositionDevice,
    sprite: &Sprite,
    surface: IDCompositionSurface,
) -> Result<Artwork> {
    unsafe {
        let position = device.CreateTranslateTransform()?;
        match sprite.left {
            Curve::Fixed(x) => position.SetOffsetX2(x * DENSITY)?,
            motion => position.SetOffsetX(&curve(device, motion, DENSITY)?)?,
        }
        match sprite.top {
            Curve::Fixed(y) => position.SetOffsetY2(y * DENSITY)?,
            motion => position.SetOffsetY(&curve(device, motion, DENSITY)?)?,
        }
        // Transform inside the sprite. Its moving origin must never be
        // rotated, sheared or scaled around the window origin.
        let transform = if let Some(motion) = sprite.transform {
            Some(match motion {
                Transform::Rotate { pivot, degrees } => {
                    let transform = device.CreateRotateTransform()?;
                    transform.SetCenterX2(pivot[0] * DENSITY)?;
                    transform.SetCenterY2(pivot[1] * DENSITY)?;
                    transform.SetAngle(&curve(device, degrees, 1.)?)?;
                    transform.into()
                }
                Transform::Scale { pivot, factor } => {
                    let transform = device.CreateScaleTransform()?;
                    transform.SetCenterX2(pivot[0] * DENSITY)?;
                    transform.SetCenterY2(pivot[1] * DENSITY)?;
                    let scale = curve(device, factor, 1.)?;
                    transform.SetScaleX(&scale)?;
                    transform.SetScaleY(&scale)?;
                    transform.into()
                }
                Transform::ShearStretch { skew, height } => {
                    let transform = device.CreateMatrixTransform()?;
                    transform.SetMatrixElement2(0, 0, 1.)?;
                    transform.SetMatrixElement(1, 0, &curve(device, skew, 1.)?)?;
                    transform.SetMatrixElement(1, 1, &curve(device, height, 1.)?)?;
                    transform.into()
                }
            })
        } else {
            None
        };
        let fade = if !matches!(sprite.opacity, Curve::Fixed(1.)) {
            let fade = device.CreateEffectGroup()?;
            fade.SetOpacity(&curve(device, sprite.opacity, 1.)?)?;
            Some(fade)
        } else {
            None
        };
        Ok(Artwork {
            bounds: sprite.swept_bounds(),
            surface,
            position,
            transform,
            fade,
        })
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
