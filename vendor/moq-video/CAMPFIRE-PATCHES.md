Local copy of moq-video 0.1.23 from crates.io. Upstream source metadata is retained. The original license texts are included in Campfire's Windows and Ubuntu catalogs under assets/licenses/.

Campfire changes: decode::Config accepts validated coded input dimensions. The Media Foundation HEVC decoder receives its input dimensions and an NV12 output type before BEGIN_STREAMING. Existing H.264 initialization is preserved. This avoids starting HEVC MFTs with incomplete media types.

Windows encoders and decoders retain the Media Foundation activation object, unbind the D3D manager and shut the object down before releasing the transform. A worker can hold a Media Foundation reference across codec changes. Planned retirements drain the encoder and discard the results. On cancellation the hardware encoder discards pending input and ends streaming before the asynchronous event queue closes.
