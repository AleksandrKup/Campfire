Local copy of moq-video 0.1.23 from crates.io. Original license files and upstream source metadata are retained.

Campfire changes: decode::Config accepts validated coded input dimensions. The Media Foundation HEVC decoder receives its input dimensions and an NV12 output type before BEGIN_STREAMING. Existing H.264 initialization is preserved. This avoids starting HEVC MFTs with incomplete media types.
