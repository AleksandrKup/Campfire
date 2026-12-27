# Embedded DeepFilterNet3 for Campfire

This crate owns one mono streaming noise-suppression model. It has no capture,
playback, network, download, configuration, file extraction or storage service.
Only `src/lib.rs` embeds the compressed model. libDF parses the archive and
three ONNX graphs directly in RAM; no Python or ONNX Runtime DLL is required.

## Integration contract

```rust,ignore
let mut filter = campfire_deepfilter::DeepFilterNet::new()?;
filter.set_strength(strength_percent as f32 / 100.0)?;
filter.process(&mono_frame_480, &mut enhanced_frame_480)?;
```

- 48 kHz mono normalized `f32`, 480 samples / 10 ms per call.
- `new()` is expensive. Create and retain the instance on the dedicated capture
  processing worker before opening a microphone stream. Never initialize or run
  inference in a CPAL/WASAPI callback or the GUI thread.
- **Thread affinity:** tract 0.22.7 stores `Rc<Tensor>` in `TValue`; this object is
  not `Send`/`Sync`. Construct, process and destroy it on its owning worker. Send
  PCM and settings between threads; do not move a prepared model through a
  channel and do not add `unsafe impl Send`. This crate adds no worker of its own.
- Runtime inference can allocate. Bound the worker's PCM queues independently.
- One initialized model increased resident memory by about 28 MB in the local
  Ubuntu comparison; this is a measured preparation/warmup figure, not a hard
  upper bound for all CPUs/builds. Model bytes add 7,983,136 bytes to the EXE.
- Invalid non-finite/out-of-range PCM or invalid strength/attenuation settings
  return `Err` before processing. Output is cleared on errors; the caller owns
  any stream failure policy. Enhanced output is finite but may exceed unit peak;
  keep the downstream output limiter rather than adding an undocumented limiter.
- Use a new instance for a new independent stream. libDF's `init()` is not a full
  recurrent-state reset and is not exposed by the wrapper.
- After a temporary bypass or input gap, `clear_audio_history()` discards STFT
  overlap and spectral FIFO contents in place, preserving the prepared model,
  adaptation, FIFO lengths and current strength transition. It does not infer
  dummy frames: low-RMS early skipping makes silence an unreliable flush.

## Continuous strength, attenuation and delay

`set_strength()` accepts every finite value from 0 to 1 without discrete Low/High
steps. Strength `s` sets the retained-noise coefficient `a = 1 - s`.
`set_attenuation_limit_db(d)` instead sets `a = 10^(-d/20)`, with 100 dB denoting
unlimited suppression (`a = 0`) as in libDF. Invalid values do not change state.
Changes in `a` are limited to 0.1 per frame: a complete slider travel settles in
100 ms. Settings made before the first valid frame apply immediately, so a low
initial strength never starts at full suppression. Updating strength never
rebuilds the model.

libDF applies `enhanced_spectrum * (1-a) + aligned_input_spectrum * a` before
inverse STFT. Both spectra describe the SAME delayed frame. This retains libDF's
native attenuation-limit behavior without mixing current dry PCM with delayed
processed speech, which would add comb filtering and an audible double voice.

The upstream 0 dB shortcut returned current PCM immediately. It is removed here:
even strength zero stays on the delayed STFT path and advances model state.
Likewise, finite attenuation no longer triggers the very-low-RMS early-silence
shortcut, which would otherwise discard the promised residual input.

The fixed model has FFT=960, hop=480, lookahead=2. `latency_samples()` returns
`960 - 480 + 2 * 480 = 1440` (30 ms alignment delay), unchanged by strength.
Collecting a frame adds up to 10 ms, so frame-inclusive nominal delay is 40 ms,
before compute/device/network buffers. **Full Off is a separate pipeline bypass**
that skips noise suppression and its latency. Strength zero is not that bypass.

Post-filter remains disabled. No additional AGC, AEC or VAD gate is added here.
The existing capture pipeline decides which other stages precede/follow NS.

## Upstream and local changes

Source: [Rikorose/DeepFilterNet](https://github.com/Rikorose/DeepFilterNet), revision
`7b14b895fe7fc42cab72b4a4c1e49c982bd6404b`, libDF `0.5.7-pre`; tract pinned to
`0.22.7` for Campfire. The original source revision and model are unchanged.
The model is `DeepFilterNet3_onnx.tar.gz` from the same commit, SHA-256
`c94d91f70911001c946e0fabb4aa9adc37045f45a03b56008cb0c8244cb63616`.

Only upstream `libDF/src/lib.rs` and `libDF/src/tract.rs` are needed. The custom
runtime manifest has no CLI, training/dataset, HDF5, Python, codecs, transforms,
rubato, logger channel, default-model, low-latency-model or duplicate model
feature. Archive/model load APIs accepting disk paths are removed. FFT, neural
graphs and default inference thresholds remain the upstream implementation.

Local modifications to those files:

1. Remove unused module/default-model/file-loader entry points and two unused
   raw-slice view helpers; keep the byte-backed model loader and CPU inference.
2. Keep the aligned spectral path at 0 dB and preserve quiet residual PCM with a
   finite attenuation limit, as described above.
3. Use `Rc::make_mut` / `Arc::make_mut` for the two small feature tensors before
   obtaining mutable views, replacing a cast from shared/constant storage.
4. Spell inferred view lifetimes explicitly for current Rust diagnostics.
5. Add this validated mono wrapper, coefficient smoothing and focused tests.
6. Derive writable complex/real views from `as_mut_ptr()` on exclusive mutable
   slices/views rather than casting pointers obtained by shared `as_ptr()`.
7. Apply initial strength/attenuation settings before the first valid input
   immediately; only changes to an already running stream are smoothed.
8. Add an explicit in-place audio-history clear for temporary bypass/gaps,
   including analysis/synthesis overlap, both spectral FIFOs and skip state.
9. Adapt graph symbols and array reshaping to the patched tract 0.22.7 and
   ndarray 0.16 APIs while keeping the embedded model and stream format.

The source provenance and original file checksums are recorded in
`provenance.json`. The model hash is also asserted by a test. Test execution is
coordinated by Campfire's fixed test runner; do not launch ad-hoc test EXEs.

## Redistribution

Upstream code **and model weights** are dual-licensed MIT OR Apache-2.0 according
to the pinned upstream README. `LICENSE-MIT`, `LICENSE-APACHE` and upstream
`LICENSE` are included here. Keep this attribution and license notices when
distributing the model inside Campfire. The locally added wrapper and changes
are provided under the same dual license. Other dependencies retain their own
licenses and must remain in Campfire's third-party notices.
