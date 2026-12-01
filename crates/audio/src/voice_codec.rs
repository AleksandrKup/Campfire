pub use crate::voice_wire::VoiceHeader;
use crate::voice_wire::{
    MAX_VOICE_PAYLOAD_BYTES as MAX_PAYLOAD_BYTES, VOICE_HEADER_BYTES as HEADER_BYTES,
};
use bytes::Bytes;
use opus_codec::{Application, Bitrate, Channels, Decoder, Encoder, SampleRate};
use std::time::Duration;

pub const SAMPLE_RATE: u32 = 48_000;
pub const FRAME_DURATION: Duration = Duration::from_millis(20);
pub const FRAME_SAMPLES: usize = (SAMPLE_RATE / 50) as usize;
const TARGET_BITRATE: i32 = 128_000;
pub(super) const CODEC_SAMPLE_RATE: SampleRate = SampleRate::Hz48000;

pub fn parse_packet(packet: &Bytes) -> Option<(VoiceHeader, Bytes)> {
    Some((VoiceHeader::parse(packet)?, packet.slice(HEADER_BYTES..)))
}

pub struct VoiceEncoder(Encoder);

impl VoiceEncoder {
    pub fn new() -> opus_codec::Result<Self> {
        let mut encoder = Encoder::new(CODEC_SAMPLE_RATE, Channels::Mono, Application::Voip)?;
        encoder.set_bitrate(Bitrate::Custom(TARGET_BITRATE))?;
        encoder.set_vbr_constraint(true)?;
        Ok(Self(encoder))
    }

    pub fn encode(&mut self, header: VoiceHeader, samples: &[i16]) -> opus_codec::Result<Bytes> {
        debug_assert_eq!(samples.len(), FRAME_SAMPLES);
        let mut payload = [0; MAX_PAYLOAD_BYTES];
        let count = self.0.encode(samples, &mut payload)?;
        let mut packet = Vec::with_capacity(HEADER_BYTES + count);
        packet.extend_from_slice(&header.encode());
        packet.extend_from_slice(&payload[..count]);
        Ok(Bytes::from(packet))
    }
}

pub struct VoiceDecoder {
    decoder: Decoder,
    last_sequence: Option<u64>,
}

impl VoiceDecoder {
    pub fn new() -> opus_codec::Result<Self> {
        Ok(Self {
            decoder: Decoder::new(CODEC_SAMPLE_RATE, Channels::Mono)?,
            last_sequence: None,
        })
    }

    pub fn decode(&mut self, sequence: u64, payload: Option<&[u8]>) -> [f32; FRAME_SAMPLES] {
        let consecutive = self
            .last_sequence
            .and_then(|previous| previous.checked_add(1))
            == Some(sequence);
        if self.last_sequence.is_some() && !consecutive {
            let _ = self.decoder.reset();
        }
        self.last_sequence = Some(sequence);
        let mut samples = [0.0; FRAME_SAMPLES];
        if let Some(payload) = payload
            && opus_codec::packet_sample_count(payload, CODEC_SAMPLE_RATE)
                .is_ok_and(|count| count == FRAME_SAMPLES)
            && opus_codec::packet_channels(payload).is_ok_and(|channels| channels == Channels::Mono)
            && self
                .decoder
                .decode_float(payload, &mut samples, false)
                .is_ok_and(|count| count == FRAME_SAMPLES)
        {
            return samples;
        }
        if !consecutive
            || !self
                .decoder
                .decode_float(&[], &mut samples, false)
                .is_ok_and(|count| count == FRAME_SAMPLES)
        {
            samples.fill(0.0);
        }
        samples
    }
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod test_support {
    use super::*;

    pub fn accepts_only_framed_opus_and_handles_loss_in_playout_order() {
        let mut encoder = VoiceEncoder::new().unwrap();
        let mut decoder = VoiceDecoder::new().unwrap();
        let input: Vec<_> = (0..FRAME_SAMPLES)
            .map(|sample| (20_000.0 * (sample as f32 * 0.25).sin()) as i16)
            .collect();
        let mut total_bytes = 0;
        for sequence in 0..12 {
            let encoded = encoder
                .encode(
                    VoiceHeader {
                        session: 8,
                        sequence,
                    },
                    &input,
                )
                .unwrap();
            let (header, payload) = parse_packet(&encoded).unwrap();
            assert_eq!(&encoded[..4], b"CFO1");
            assert_eq!(&encoded[4..12], &8_u64.to_be_bytes());
            assert_eq!(&encoded[12..HEADER_BYTES], &sequence.to_be_bytes());
            assert_eq!(payload.as_ptr(), encoded[HEADER_BYTES..].as_ptr());
            total_bytes += encoded.len();
            assert_eq!(header.session, 8);
            assert_eq!(header.sequence, sequence);
            let samples = decoder.decode(sequence, (sequence != 5).then_some(payload.as_ref()));
            assert!(samples.iter().all(|sample| sample.is_finite()));
            if sequence > 1 {
                assert!(samples.iter().map(|sample| sample * sample).sum::<f32>() > 1.0);
            }
        }
        assert!(total_bytes > 12 * (HEADER_BYTES + 256));
        assert!(total_bytes <= 12 * (HEADER_BYTES + MAX_PAYLOAD_BYTES));
        let mut oversized = vec![0; HEADER_BYTES + MAX_PAYLOAD_BYTES + 1];
        oversized[..4].copy_from_slice(b"CFO1");
        assert!(VoiceHeader::parse(&oversized).is_none());
        assert!(parse_packet(&Bytes::from(vec![0; 656])).is_none());
        assert!(VoiceHeader::parse(b"CFO1").is_none());
        let discontinuity = decoder.decode(1000, None);
        assert!(discontinuity.iter().all(|sample| *sample == 0.0));
    }
}
