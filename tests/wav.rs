// Memory: mem_1ChaRYA6npD2rGb3zUmGsi
use floor_burst::audio::{S24_MAX, S24_MIN};
use floor_burst::timeline::{Beats, TimeUs, Timeline};
use floor_burst::wav::{parse_wav_bytes, read_wav_file, write_s24le_wav};

fn wav(format: u16, bits: u16, channels: u16, data: &[u8]) -> Vec<u8> {
    let mut body = b"WAVEJUNK".to_vec();
    body.extend(3u32.to_le_bytes());
    body.extend([1, 2, 3, 0]); // odd-sized metadata with padding
    body.extend(b"fmt ");
    body.extend(16u32.to_le_bytes());
    body.extend(format.to_le_bytes());
    body.extend(channels.to_le_bytes());
    body.extend(48_000u32.to_le_bytes());
    let align = channels * bits / 8;
    body.extend((48_000u32 * u32::from(align)).to_le_bytes());
    body.extend(align.to_le_bytes());
    body.extend(bits.to_le_bytes());
    body.extend(b"LIST");
    body.extend(2u32.to_le_bytes());
    body.extend([0, 0]);
    body.extend(b"data");
    body.extend((data.len() as u32).to_le_bytes());
    body.extend(data);
    if data.len() % 2 == 1 {
        body.push(0);
    }
    let mut result = b"RIFF".to_vec();
    result.extend((body.len() as u32).to_le_bytes());
    result.extend(body);
    result
}

#[test]
fn decodes_pcm_and_float_with_metadata_and_mono_duplication() {
    for (format, bits, data, expected) in [
        (
            1,
            16,
            [-32768i16, 0, 32767]
                .into_iter()
                .flat_map(i16::to_le_bytes)
                .collect::<Vec<_>>(),
            vec![S24_MIN, 0, 32767 << 8],
        ),
        (
            1,
            24,
            vec![0, 0, 128, 0, 0, 0, 255, 255, 127],
            vec![S24_MIN, 0, S24_MAX],
        ),
        (
            1,
            32,
            [i32::MIN, 0, i32::MAX]
                .into_iter()
                .flat_map(i32::to_le_bytes)
                .collect(),
            vec![S24_MIN, 0, S24_MAX],
        ),
        (
            3,
            32,
            [-1f32, 0., 1.]
                .into_iter()
                .flat_map(f32::to_le_bytes)
                .collect(),
            vec![S24_MIN, 0, S24_MAX],
        ),
    ] {
        let audio = parse_wav_bytes(&wav(format, bits, 1, &data)).unwrap();
        assert_eq!(audio.sample_rate, 48_000);
        assert_eq!(
            audio.samples,
            expected
                .into_iter()
                .flat_map(|v| [v, v])
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn wav_roundtrip_chunks_preserve_samples_timestamps_and_partial_tail() {
    let path = std::env::temp_dir().join(format!("floor-burst-wav-{}.wav", std::process::id()));
    let samples: Vec<i32> = (0..962).map(|v| v * 137 - 60_000).collect();
    write_s24le_wav(&path, &samples, 48_000, 2).unwrap();
    let audio = read_wav_file(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(audio.samples, samples);
    let timeline = Timeline::with_bpm(123., TimeUs(1_000_000));
    let chunks = audio.chunks(&timeline, 480).unwrap();
    assert_eq!(chunks.len(), 2);
    assert_eq!(chunks[1].seq, 1);
    assert_eq!(chunks[1].num_frames, 1);
    assert_eq!(chunks[1].begin_time_us, TimeUs(1_010_000));
    assert_eq!(chunks[1].begin_beats, timeline.to_beats(TimeUs(1_010_000)));
    let free_chunks = audio
        .chunks(&Timeline::real_time(TimeUs(1_000_000)), 480)
        .unwrap();
    assert_eq!(free_chunks[1].begin_time_us, TimeUs(1_010_000));
    assert_eq!(free_chunks[1].begin_beats, Beats(0));
    let decoded: Vec<_> = chunks
        .iter()
        .flat_map(|c| {
            (0..c.num_frames as usize)
                .flat_map(move |f| (0..2).map(move |ch| c.read_sample_s24(f, ch)))
        })
        .collect();
    assert_eq!(decoded, samples);
    assert!(audio.chunks(&timeline, 0).is_err());
}

#[test]
fn rejects_truncation_unsupported_format_rate_and_partial_frames() {
    let valid = wav(1, 24, 2, &[0; 12]);
    for end in 0..valid.len() {
        assert!(
            parse_wav_bytes(&valid[..end]).is_err(),
            "truncated at {end}"
        );
    }
    for bad in [
        wav(1, 8, 2, &[0; 8]),
        wav(1, 24, 3, &[0; 9]),
        wav(1, 24, 2, &[0; 7]),
        wav(3, 32, 1, &f32::NAN.to_le_bytes()),
    ] {
        assert!(parse_wav_bytes(&bad).is_err());
    }
    let mut rate = valid.clone();
    rate[36..40].copy_from_slice(&44_100u32.to_le_bytes());
    assert!(parse_wav_bytes(&rate).is_err());
}

#[test]
fn loader_preserves_sample_rate_and_writer_pads_odd_mono_data() {
    let path = std::env::temp_dir().join(format!("floor-burst-mono-{}.wav", std::process::id()));
    write_s24le_wav(&path, &[1, -2, 3], 44_100, 1).unwrap();
    let audio = read_wav_file(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(audio.sample_rate, 44_100);
    assert_eq!(audio.samples, vec![1, 1, -2, -2, 3, 3]);
    let t = Timeline::with_bpm(120., TimeUs(0));
    let chunks = audio.chunks(&t, 2).unwrap();
    assert_eq!(chunks[1].sample_rate, 44_100);
    assert_eq!(chunks[1].begin_time_us, TimeUs(45));
}
