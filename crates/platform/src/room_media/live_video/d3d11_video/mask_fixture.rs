//! This opt-in test reads a small area of a synthetic decoder picture only.
//! Presentation in the application never maps the video back to host memory.
use super::*;
use anyhow::ensure;
use std::time::{Duration, Instant};

const SAMPLE: u32 = 360;
const HOLE: RECT = RECT {
    left: 32,
    top: 24,
    right: 338,
    bottom: 335,
};

pub(in crate::room_media::live_video) fn verify_mask_pixels(
    source: &dyn NativePicture,
) -> Result<()> {
    let device = source.device();
    let context = unsafe { device.GetImmediateContext()? };
    let description = D3D11_TEXTURE2D_DESC {
        Width: source.width(),
        Height: source.height(),
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        ..Default::default()
    };
    let mut surface = None;
    unsafe {
        device.CreateTexture2D(&description, None, Some(&mut surface))?;
    }
    let mut converter = VideoProcessor::new(source)?;
    let target = converter.output(surface.context("Test target")?)?;
    let staging = D3D11_TEXTURE2D_DESC {
        Width: SAMPLE,
        Height: SAMPLE,
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        ..description
    };
    let mut readback = None;
    unsafe {
        device.CreateTexture2D(&staging, None, Some(&mut readback))?;
    }
    let readback = readback.context("Test staging texture")?;
    let mut reference = None;
    let full = RECT {
        left: 0,
        top: 0,
        right: source.width() as i32,
        bottom: source.height() as i32,
    };
    for fallback in [false, true] {
        if fallback {
            converter.mask = MaskWriter::copy_fallback(device, &context)?;
        }
        let backend = match &converter.mask {
            MaskWriter::Clear(_) => "ClearView",
            MaskWriter::Copy { .. } => "copy",
        };
        for mask in [None, Some(full), Some(HOLE), None] {
            let _input = if mask == Some(full) {
                converter.submit_mask(&target, mask.as_slice())?;
                None
            } else {
                Some(converter.submit(source, Color::Bt709Limited, &target, mask.as_slice())?)
            };
            let deadline = Instant::now() + Duration::from_secs(2);
            while !converter.wait_for_completion()? {
                ensure!(Instant::now() < deadline, "Mask test conversion timeout");
            }
            let pixels = sample(&context, &target, &readback)?;
            let original = reference.get_or_insert_with(|| pixels.clone());
            ensure!(
                original.iter().all(|pixel| pixel[3] == 255),
                "Non-opaque video before hover"
            );
            for (index, pixel) in pixels.iter().enumerate() {
                let x = (index as u32 % SAMPLE) as i32;
                let y = (index as u32 / SAMPLE) as i32;
                let covered = mask.is_some_and(|area| {
                    (area.left..area.right).contains(&x) && (area.top..area.bottom).contains(&y)
                });
                let expected = if covered { [0; 4] } else { original[index] };
                ensure!(
                    *pixel == expected,
                    "{backend} mask {mask:?}: unexpected {pixel:?} at {x},{y}, expected {expected:?}"
                );
            }
        }
        eprintln!("GPU mask {backend}: opaque -> fully hidden -> controls only -> original pixels");
    }
    Ok(())
}

fn sample(
    context: &ID3D11DeviceContext,
    target: &VideoTarget,
    readback: &ID3D11Texture2D,
) -> Result<Vec<[u8; 4]>> {
    let area = D3D11_BOX {
        right: SAMPLE,
        bottom: SAMPLE,
        back: 1,
        ..Default::default()
    };
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    let mut pixels = Vec::with_capacity((SAMPLE * SAMPLE) as usize);
    // The sample is inside the fixture's 4K texture. Only read the mapped
    // subresource before Unmap, using its actual driver-provided row pitch.
    unsafe {
        context.CopySubresourceRegion(readback, 0, 0, 0, 0, &target.texture, 0, Some(&area));
        context.Map(readback, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        for row in 0..SAMPLE {
            let start = mapped
                .pData
                .cast::<u8>()
                .add((row * mapped.RowPitch) as usize);
            pixels.extend_from_slice(std::slice::from_raw_parts(
                start.cast::<[u8; 4]>(),
                SAMPLE as usize,
            ));
        }
        context.Unmap(readback, 0);
    }
    Ok(pixels)
}
