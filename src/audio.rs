//! 自己記述 `AudioChunk` と 24-bit / 48kHz signed little-endian PCM エンコード・デコード。
//! Memory: `mem_1ChYqoEqzifLSKCqyQU1UG`

use bytes::{BufMut, Bytes, BytesMut};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::timeline::{Beats, TimeUs};

pub const DEFAULT_SAMPLE_RATE: u32 = 48_000;
pub const DEFAULT_CHANNELS: u8 = 2;
pub const AUDIO_CHUNK_HEADER_LEN: usize = 32;

pub const S24_MAX: i32 = 8_388_607;
pub const S24_MIN: i32 = -8_388_608;
const S24_SCALE: f32 = 8_388_608.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum AudioCodec {
    PcmS24Le = 1,
    PcmF32Le = 2,
}

impl AudioCodec {
    pub fn from_tag(tag: u8) -> Result<Self, AudioError> {
        match tag {
            1 => Ok(Self::PcmS24Le),
            2 => Ok(Self::PcmF32Le),
            other => Err(AudioError::UnknownCodec(other)),
        }
    }

    pub fn bytes_per_sample(self) -> usize {
        match self {
            Self::PcmS24Le => 3,
            Self::PcmF32Le => 4,
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum AudioError {
    #[error("header too short: {0} bytes")]
    HeaderTooShort(usize),
    #[error("unknown codec tag: {0}")]
    UnknownCodec(u8),
    #[error("invalid audio format: sample_rate={sample_rate}, channels={channels}")]
    InvalidFormat { sample_rate: u32, channels: u8 },
    #[error("payload length mismatch: expected {expected}, got {actual}")]
    PayloadLengthMismatch { expected: usize, actual: usize },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioChunk {
    pub seq: u64,
    pub begin_time_us: TimeUs,
    pub begin_beats: Beats,
    pub num_frames: u16,
    pub sample_rate: u32,
    pub channels: u8,
    pub codec: AudioCodec,
    pub payload: Bytes,
}

pub fn pack_s24le(sample: i32) -> [u8; 3] {
    let clamped = sample.clamp(S24_MIN, S24_MAX);
    let le = clamped.to_le_bytes();
    [le[0], le[1], le[2]]
}

pub fn unpack_s24le(bytes: [u8; 3]) -> i32 {
    let raw = (bytes[0] as i32) | ((bytes[1] as i32) << 8) | ((bytes[2] as i32) << 16);
    (raw << 8) >> 8
}

pub fn s24_to_f32(sample: i32) -> f32 {
    (sample.clamp(S24_MIN, S24_MAX) as f32) / S24_SCALE
}

pub fn f32_to_s24(sample: f32) -> i32 {
    ((sample.clamp(-1.0, 1.0) * S24_SCALE).round() as i32).clamp(S24_MIN, S24_MAX)
}

impl AudioChunk {
    pub fn from_s24_frames(
        seq: u64,
        begin_time_us: TimeUs,
        begin_beats: Beats,
        sample_rate: u32,
        channels: u8,
        interleaved_s24: &[i32],
    ) -> Self {
        assert!(sample_rate > 0, "sample_rate must be > 0");
        assert!(channels > 0, "channels must be > 0");
        assert_eq!(
            interleaved_s24.len() % (channels as usize),
            0,
            "interleaved samples must be a multiple of channels"
        );
        let frames_usize = interleaved_s24.len() / (channels as usize);
        assert!(
            frames_usize <= (u16::MAX as usize),
            "num_frames exceeds u16::MAX"
        );
        let num_frames = frames_usize as u16;
        let mut buf = BytesMut::with_capacity(interleaved_s24.len() * 3);
        for &sample in interleaved_s24 {
            buf.put_slice(&pack_s24le(sample));
        }
        Self {
            seq,
            begin_time_us,
            begin_beats,
            num_frames,
            sample_rate,
            channels,
            codec: AudioCodec::PcmS24Le,
            payload: buf.freeze(),
        }
    }

    pub fn duration_us(&self) -> i64 {
        ((self.num_frames as i128 * 1_000_000) / (self.sample_rate as i128)) as i64
    }

    pub fn end_time_us(&self) -> TimeUs {
        TimeUs(self.begin_time_us.0.saturating_add(self.duration_us()))
    }

    pub fn read_sample_s24(&self, frame_idx: usize, channel: usize) -> i32 {
        assert!(frame_idx < self.num_frames as usize);
        assert!(channel < self.channels as usize);
        let sample_index = frame_idx * (self.channels as usize) + channel;
        match self.codec {
            AudioCodec::PcmS24Le => {
                let offset = sample_index * 3;
                unpack_s24le([
                    self.payload[offset],
                    self.payload[offset + 1],
                    self.payload[offset + 2],
                ])
            }
            AudioCodec::PcmF32Le => {
                let offset = sample_index * 4;
                let v = f32::from_le_bytes([
                    self.payload[offset],
                    self.payload[offset + 1],
                    self.payload[offset + 2],
                    self.payload[offset + 3],
                ]);
                f32_to_s24(v)
            }
        }
    }

    pub fn read_sample_f32(&self, frame_idx: usize, channel: usize) -> f32 {
        assert!(frame_idx < self.num_frames as usize);
        assert!(channel < self.channels as usize);
        let sample_index = frame_idx * (self.channels as usize) + channel;
        match self.codec {
            AudioCodec::PcmS24Le => s24_to_f32(self.read_sample_s24(frame_idx, channel)),
            AudioCodec::PcmF32Le => {
                let offset = sample_index * 4;
                f32::from_le_bytes([
                    self.payload[offset],
                    self.payload[offset + 1],
                    self.payload[offset + 2],
                    self.payload[offset + 3],
                ])
            }
        }
    }

    pub fn encode_bytes(&self) -> Bytes {
        let mut buf = BytesMut::with_capacity(AUDIO_CHUNK_HEADER_LEN + self.payload.len());
        buf.put_u64_le(self.seq);
        buf.put_i64_le(self.begin_time_us.0);
        buf.put_i64_le(self.begin_beats.0);
        buf.put_u16_le(self.num_frames);
        buf.put_u32_le(self.sample_rate);
        buf.put_u8(self.channels);
        buf.put_u8(self.codec as u8);
        buf.put_slice(&self.payload);
        buf.freeze()
    }

    pub fn decode_bytes(data: &[u8]) -> Result<Self, AudioError> {
        if data.len() < AUDIO_CHUNK_HEADER_LEN {
            return Err(AudioError::HeaderTooShort(data.len()));
        }
        let seq = u64::from_le_bytes(data[0..8].try_into().unwrap());
        let begin_time_us = TimeUs(i64::from_le_bytes(data[8..16].try_into().unwrap()));
        let begin_beats = Beats(i64::from_le_bytes(data[16..24].try_into().unwrap()));
        let num_frames = u16::from_le_bytes(data[24..26].try_into().unwrap());
        let sample_rate = u32::from_le_bytes(data[26..30].try_into().unwrap());
        let channels = data[30];
        let codec = AudioCodec::from_tag(data[31])?;

        if sample_rate == 0 || channels == 0 {
            return Err(AudioError::InvalidFormat {
                sample_rate,
                channels,
            });
        }

        let expected_payload =
            (num_frames as usize) * (channels as usize) * codec.bytes_per_sample();
        let actual_payload = data.len() - AUDIO_CHUNK_HEADER_LEN;
        if actual_payload != expected_payload {
            return Err(AudioError::PayloadLengthMismatch {
                expected: expected_payload,
                actual: actual_payload,
            });
        }

        Ok(Self {
            seq,
            begin_time_us,
            begin_beats,
            num_frames,
            sample_rate,
            channels,
            codec,
            payload: Bytes::copy_from_slice(&data[AUDIO_CHUNK_HEADER_LEN..]),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s24le_pack_and_unpack_preserves_signed_24bit_extremes() {
        let cases = [
            0_i32, 1, -1, 123_456, -654_321, 8_388_607,  // +2^23 - 1 (max 24-bit signed)
            -8_388_608, // -2^23 (min 24-bit signed)
        ];
        for sample in cases {
            let packed = pack_s24le(sample);
            let unpacked = unpack_s24le(packed);
            assert_eq!(unpacked, sample, "failed for sample {sample}");
        }
    }

    #[test]
    fn audio_chunk_24_48_binary_roundtrip_and_sample_read() {
        // 480 frames (10ms @ 48kHz), 2ch = 960 samples = 2,880 bytes payload
        let num_frames = 480_usize;
        let mut samples = Vec::with_capacity(num_frames * 2);
        for i in 0..num_frames {
            let left = (i as i32) * 1000 - 200_000;
            let right = -left;
            samples.push(left);
            samples.push(right);
        }

        let chunk = AudioChunk::from_s24_frames(
            42,
            TimeUs(1_000_000),
            Beats(2_000_000),
            DEFAULT_SAMPLE_RATE,
            DEFAULT_CHANNELS,
            &samples,
        );

        assert_eq!(chunk.num_frames, 480);
        assert_eq!(chunk.payload.len(), 2_880);
        assert_eq!(chunk.duration_us(), 10_000);
        assert_eq!(chunk.end_time_us(), TimeUs(1_010_000));
        assert_eq!(chunk.read_sample_s24(10, 0), 10 * 1000 - 200_000);
        assert_eq!(chunk.read_sample_s24(10, 1), -(10 * 1000 - 200_000));

        let wire = chunk.encode_bytes();
        let decoded = AudioChunk::decode_bytes(&wire).expect("decode should succeed");
        assert_eq!(decoded, chunk);
    }

    #[test]
    fn decode_bytes_rejects_zero_sample_rate_or_zero_channels() {
        let mut bad = vec![0_u8; AUDIO_CHUNK_HEADER_LEN];
        bad[30] = 2; // channels = 2, sample_rate = 0
        bad[31] = AudioCodec::PcmS24Le as u8;
        assert_eq!(
            AudioChunk::decode_bytes(&bad),
            Err(AudioError::InvalidFormat {
                sample_rate: 0,
                channels: 2
            })
        );

        bad[26..30].copy_from_slice(&48_000_u32.to_le_bytes());
        bad[30] = 0; // channels = 0
        assert_eq!(
            AudioChunk::decode_bytes(&bad),
            Err(AudioError::InvalidFormat {
                sample_rate: 48_000,
                channels: 0
            })
        );
    }
}
