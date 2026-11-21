use super::process_handles;
use anyhow::{Context, Result, ensure};
use std::{ptr, slice, thread, time::Duration};
use windows::{
    Win32::{
        Media::MediaFoundation::{
            IMFActivate, IMFShutdown, IMFTransform, MF_VERSION, MFMediaType_Video,
            MFSHUTDOWN_COMPLETED, MFSTARTUP_FULL, MFShutdown, MFStartup,
            MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER,
            MFT_REGISTER_TYPE_INFO, MFTEnumEx, MFVideoFormat_H264, MFVideoFormat_NV12,
        },
        System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
    },
    core::Interface,
};

#[derive(Clone, Copy, Debug)]
enum EncoderShutdown {
    Release,
    Activation,
    Transform,
}

#[test]
#[ignore = "requires a hardware H.264 Media Foundation encoder"]
fn bare_media_foundation_encoder_activation_handle_counts() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let _com = ComApartment;
    unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL)? };
    let _media_foundation = MediaFoundation;
    let settle_time = Duration::from_millis(250);

    for _ in 0..2 {
        activate_and_release_encoder(EncoderShutdown::Activation)?;
        thread::sleep(settle_time);
    }
    for shutdown in [
        EncoderShutdown::Release,
        EncoderShutdown::Activation,
        EncoderShutdown::Transform,
        EncoderShutdown::Release,
        EncoderShutdown::Activation,
        EncoderShutdown::Transform,
    ] {
        let before = process_handles()?;
        let mut samples = Vec::with_capacity(6);
        for _ in 0..6 {
            activate_and_release_encoder(shutdown)?;
            thread::sleep(settle_time);
            samples.push(process_handles()?);
        }
        let after = samples.last().copied().context("No measured activations")?;
        let difference = i64::from(after) - i64::from(before);
        println!(
            "MF_ACTIVATION_HANDLES {shutdown:?} {before} -> {samples:?}, delta {difference:+}"
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires a hardware H.264 Media Foundation encoder"]
fn release_media_foundation_between_encoder_activations() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let _com = ComApartment;
    measure_platform_cycles(media_foundation_cycle)
}

#[test]
#[ignore = "requires a hardware H.264 Media Foundation encoder"]
fn release_com_and_media_foundation_between_encoder_activations() -> Result<()> {
    measure_platform_cycles(com_and_media_foundation_cycle)
}

#[test]
#[ignore = "requires a hardware H.264 Media Foundation encoder"]
fn release_worker_thread_between_encoder_activations() -> Result<()> {
    measure_platform_cycles(|activate_encoder| {
        // Sample in the caller after the OS thread exits and its handle is released.
        thread::Builder::new()
            .spawn(move || com_and_media_foundation_cycle(activate_encoder))?
            .join()
            .map_err(|_| anyhow::anyhow!("Media Foundation worker panicked"))?
    })
}

fn com_and_media_foundation_cycle(activate_encoder: bool) -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let _com = ComApartment;
    media_foundation_cycle(activate_encoder)
}

fn media_foundation_cycle(activate_encoder: bool) -> Result<()> {
    unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL)? };
    let activation_result = if activate_encoder {
        activate_and_release_encoder(EncoderShutdown::Activation)
    } else {
        Ok(())
    };
    let shutdown_result = unsafe { MFShutdown() };
    activation_result?;
    shutdown_result.context("MFShutdown failed")
}

fn measure_platform_cycles(mut cycle: impl FnMut(bool) -> Result<()>) -> Result<()> {
    let settle_time = Duration::from_millis(250);
    for _ in 0..2 {
        cycle(true)?;
        thread::sleep(settle_time);
    }
    for activate_encoder in [false, true, false, true] {
        let before = process_handles()?;
        let mut samples = Vec::with_capacity(6);
        let mut after = before;
        for _ in 0..6 {
            cycle(activate_encoder)?;
            thread::sleep(settle_time);
            after = process_handles()?;
            samples.push(after);
        }
        thread::sleep(Duration::from_secs(1));
        let settled = process_handles()?;
        let difference = i64::from(after) - i64::from(before);
        println!(
            "MF_SCOPE_HANDLES encoder={activate_encoder} {before} -> {samples:?}, delta {difference:+}, settled {settled}"
        );
    }
    Ok(())
}

fn activate_and_release_encoder(shutdown: EncoderShutdown) -> Result<()> {
    let input = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_NV12,
    };
    let output = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    let mut entries: *mut Option<IMFActivate> = ptr::null_mut();
    let mut count = 0;
    unsafe {
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
            Some(&input),
            Some(&output),
            &mut entries,
            &mut count,
        )?;
    }
    ensure!(!entries.is_null(), "No hardware H.264 encoder activations");
    // Take ownership of the COM references before freeing the enumeration array.
    let activations = unsafe {
        let activations = slice::from_raw_parts_mut(entries, count as usize)
            .iter_mut()
            .filter_map(Option::take)
            .collect::<Vec<_>>();
        CoTaskMemFree(Some(entries.cast()));
        activations
    };
    let (activation, transform) = activations
        .into_iter()
        .find_map(|activation| {
            unsafe { activation.ActivateObject::<IMFTransform>() }
                .ok()
                .map(|transform| (activation, transform))
        })
        .context("Could not activate a hardware H.264 encoder")?;

    match shutdown {
        EncoderShutdown::Release => {}
        EncoderShutdown::Activation => unsafe { activation.ShutdownObject()? },
        EncoderShutdown::Transform => {
            let shutdown = transform.cast::<IMFShutdown>()?;
            unsafe {
                shutdown.Shutdown()?;
                ensure!(
                    shutdown.GetShutdownStatus()? == MFSHUTDOWN_COMPLETED,
                    "Encoder shutdown is still pending"
                );
            }
        }
    }
    drop(transform);
    drop(activation);
    Ok(())
}

struct ComApartment;

impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

struct MediaFoundation;

impl Drop for MediaFoundation {
    fn drop(&mut self) {
        let _ = unsafe { MFShutdown() };
    }
}
