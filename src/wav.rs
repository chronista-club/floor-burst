//! WAV I/O and timestamped stereo S24 chunks.
//! Memory: `mem_1ChaRYA6npD2rGb3zUmGsi`

use std::path::Path;

use anyhow::{Context, Result, ensure};

use crate::audio::{AudioChunk, f32_to_s24, pack_s24le, unpack_s24le};
use crate::timeline::{TimeUs, Timeline};

/// Decoded interleaved stereo, in signed 24-bit scale.
#[derive(Debug)]
pub struct WavAudio {
    pub sample_rate: u32,
    pub samples: Vec<i32>,
}

impl WavAudio {
    pub fn chunks(&self, timeline: &Timeline, chunk_frames: usize) -> Result<Vec<AudioChunk>> {
        ensure!(
            (1..=u16::MAX as usize).contains(&chunk_frames),
            "invalid chunk frame count"
        );
        ensure!(
            self.sample_rate > 0 && self.samples.len().is_multiple_of(2),
            "invalid stereo audio"
        );
        ensure!(timeline.tempo.micros_per_beat > 0, "invalid timeline tempo");
        Ok(self
            .samples
            .chunks(chunk_frames * 2)
            .enumerate()
            .map(|(seq, samples)| {
                let frame = seq as i128 * chunk_frames as i128;
                let begin = TimeUs(
                    timeline.time_origin_us.0
                        + (frame * 1_000_000 / self.sample_rate as i128) as i64,
                );
                AudioChunk::from_s24_frames(
                    seq as u64,
                    begin,
                    timeline.to_beats(begin),
                    self.sample_rate,
                    2,
                    samples,
                )
            })
            .collect())
    }
}

/// Parse RIFF/WAVE without I/O. Unknown chunks are skipped, including odd-size padding.
/// Only PCM16/24/32 and IEEE float32, mono/stereo are accepted; no implicit resampling.
pub fn parse_wav_bytes(bytes: &[u8]) -> Result<WavAudio> {
    ensure!(
        bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE",
        "expected RIFF/WAVE"
    );
    let end = (u32::from_le_bytes(bytes[4..8].try_into()?) as usize)
        .checked_add(8)
        .context("RIFF length overflow")?;
    ensure!(end >= 12 && end <= bytes.len(), "truncated RIFF");
    let mut offset = 12;
    let mut format = None;
    let mut data = None;
    while offset < end {
        ensure!(end - offset >= 8, "truncated chunk header");
        let id = &bytes[offset..offset + 4];
        let size = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into()?) as usize;
        let start = offset + 8;
        let stop = start.checked_add(size).context("chunk length overflow")?;
        let padded = stop
            .checked_add(size % 2)
            .context("chunk padding overflow")?;
        ensure!(padded <= end, "truncated chunk or padding");
        let chunk = &bytes[start..stop];
        match id {
            b"fmt " => {
                ensure!(
                    format.is_none() && size >= 16,
                    "duplicate or short fmt chunk"
                );
                let tag = u16::from_le_bytes(chunk[0..2].try_into()?);
                let channels = u16::from_le_bytes(chunk[2..4].try_into()?);
                let rate = u32::from_le_bytes(chunk[4..8].try_into()?);
                let byte_rate = u32::from_le_bytes(chunk[8..12].try_into()?);
                let align = u16::from_le_bytes(chunk[12..14].try_into()?);
                let bits = u16::from_le_bytes(chunk[14..16].try_into()?);
                ensure!(
                    matches!((tag, bits), (1, 16 | 24 | 32) | (3, 32)),
                    "unsupported WAV format {tag}/{bits}"
                );
                ensure!((1..=2).contains(&channels), "WAV requires mono or stereo");
                ensure!(rate > 0, "WAV sample rate must be positive");
                ensure!(
                    align == channels * (bits / 8)
                        && Some(byte_rate) == rate.checked_mul(u32::from(align)),
                    "invalid WAV block align or byte rate"
                );
                format = Some((tag, channels, rate, align, bits));
            }
            b"data" => {
                ensure!(data.is_none(), "multiple data chunks are unsupported");
                data = Some(chunk);
            }
            _ => {}
        }
        offset = padded;
    }
    let (tag, channels, rate, align, bits) = format.context("missing fmt chunk")?;
    let data = data.context("missing data chunk")?;
    ensure!(
        !data.is_empty() && data.len().is_multiple_of(align as usize),
        "empty data or partial audio frame"
    );
    let mut samples = Vec::with_capacity(data.len() / align as usize * 2);
    for raw in data.chunks_exact((bits / 8) as usize) {
        let value = match (tag, bits) {
            (1, 16) => i32::from(i16::from_le_bytes(raw.try_into()?)) << 8,
            (1, 24) => unpack_s24le(raw.try_into()?),
            (1, 32) => i32::from_le_bytes(raw.try_into()?) >> 8,
            (3, 32) => {
                let sample = f32::from_le_bytes(raw.try_into()?);
                ensure!(sample.is_finite(), "non-finite WAV sample");
                f32_to_s24(sample)
            }
            _ => unreachable!("validated format"),
        };
        samples.push(value);
        if channels == 1 {
            samples.push(value);
        }
    }
    Ok(WavAudio {
        sample_rate: rate,
        samples,
    })
}

pub fn read_wav_file(path: &Path) -> Result<WavAudio> {
    let bytes =
        std::fs::read(path).with_context(|| format!("failed to read WAV: {}", path.display()))?;
    parse_wav_bytes(&bytes).with_context(|| format!("invalid WAV: {}", path.display()))
}

/// Write signed 24-bit PCM, including RIFF's padding for odd-sized mono data.
pub fn write_s24le_wav(path: &Path, samples: &[i32], sample_rate: u32, channels: u8) -> Result<()> {
    ensure!(
        sample_rate > 0 && (1..=2).contains(&channels),
        "invalid WAV output format"
    );
    ensure!(
        samples.len().is_multiple_of(channels as usize),
        "partial WAV output frame"
    );
    let data_bytes = u32::try_from(samples.len())?
        .checked_mul(3)
        .context("WAV data exceeds RIFF limit")?;
    let padding = data_bytes % 2;
    let riff_size = data_bytes
        .checked_add(36 + padding)
        .context("WAV exceeds RIFF limit")?;
    let align = u16::from(channels) * 3;
    let byte_rate = sample_rate
        .checked_mul(u32::from(align))
        .context("byte rate overflow")?;
    let mut buf = Vec::with_capacity(riff_size as usize + 8);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&riff_size.to_le_bytes());
    buf.extend_from_slice(b"WAVEfmt ");
    buf.extend_from_slice(&16_u32.to_le_bytes());
    buf.extend_from_slice(&1_u16.to_le_bytes());
    buf.extend_from_slice(&u16::from(channels).to_le_bytes());
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&byte_rate.to_le_bytes());
    buf.extend_from_slice(&align.to_le_bytes());
    buf.extend_from_slice(&24_u16.to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());
    for &sample in samples {
        buf.extend_from_slice(&pack_s24le(sample));
    }
    if padding != 0 {
        buf.push(0);
    }
    std::fs::write(path, buf).with_context(|| format!("failed to write WAV: {}", path.display()))
}
