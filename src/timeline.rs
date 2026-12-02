//! 共通 Timeline（物理時間 `TimeUs` 正本 ＋ 任意の拍変換 `Option<Tempo>`）と `GhostXForm` 時計変換。
//! Memory: `mem_1ChYqoEqzifLSKCqyQU1UG`, `mem_1Chc2LeUbgKnpuJuTPTF3C`, `mem_1Chc6NFZiiBVWEyFavb9Eg`

use serde::{Deserialize, Serialize};

pub const MICROBEATS_PER_BEAT: i64 = 1_000_000;
pub const MICROS_PER_MINUTE: i64 = 60_000_000;

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct TimeUs(pub i64);

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct Beats(pub i64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tempo {
    pub micros_per_beat: i64,
}

impl Tempo {
    pub fn from_bpm(bpm: f64) -> Self {
        assert!(bpm > 0.0, "BPM must be positive");
        let micros_per_beat = ((MICROS_PER_MINUTE as f64) / bpm).round() as i64;
        Self { micros_per_beat }
    }

    pub fn bpm(&self) -> f64 {
        (MICROS_PER_MINUTE as f64) / (self.micros_per_beat as f64)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timeline {
    #[serde(default)]
    pub tempo: Option<Tempo>,
    #[serde(default)]
    pub beat_origin: Beats,
    pub time_origin_us: TimeUs,
}

impl Timeline {
    /// BPM を持たない純粋な実時間 `TimeUs` タイムライン（生バンドのフリー演奏・朗読・演劇・空間待機状態）。
    pub fn real_time(time_origin_us: TimeUs) -> Self {
        Self {
            tempo: None,
            beat_origin: Beats(0),
            time_origin_us,
        }
    }

    /// 指定 BPM を持つタイムライン。
    pub fn with_bpm(bpm: f64, time_origin_us: TimeUs) -> Self {
        Self {
            tempo: Some(Tempo::from_bpm(bpm)),
            beat_origin: Beats(0),
            time_origin_us,
        }
    }

    pub fn is_valid(&self) -> bool {
        self.tempo.is_none_or(|t| t.micros_per_beat > 0)
    }

    /// `tempo` が設定されている場合のみ `TimeUs` からマイクロ拍 `Beats` を導出する。
    pub fn beat_at(&self, time_us: TimeUs) -> Option<Beats> {
        let tempo = self.tempo.filter(|t| t.micros_per_beat > 0)?;
        let delta_us = (time_us.0 - self.time_origin_us.0) as i128;
        let delta_beats =
            (delta_us * (MICROBEATS_PER_BEAT as i128)) / (tempo.micros_per_beat as i128);
        Some(Beats(self.beat_origin.0 + (delta_beats as i64)))
    }

    /// 32-byte `AudioChunk` ヘッダ等の互換用: Free-Time 時は `Beats(0)` を返す。
    pub fn to_beats(&self, time_us: TimeUs) -> Beats {
        self.beat_at(time_us).unwrap_or(Beats(0))
    }

    pub fn from_beats(&self, beats: Beats) -> TimeUs {
        let Some(tempo) = self.tempo.filter(|t| t.micros_per_beat > 0) else {
            return self.time_origin_us;
        };
        let delta_beats = (beats.0 - self.beat_origin.0) as i128;
        let delta_us =
            (delta_beats * (tempo.micros_per_beat as i128)) / (MICROBEATS_PER_BEAT as i128);
        TimeUs(self.time_origin_us.0 + (delta_us as i64))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GhostXForm {
    pub slope: f64,
    pub intercept_us: i64,
}

impl Default for GhostXForm {
    fn default() -> Self {
        Self {
            slope: 1.0,
            intercept_us: 0,
        }
    }
}

impl GhostXForm {
    pub fn host_to_ghost(&self, host_time_us: i64) -> TimeUs {
        let scaled = ((host_time_us as f64) * self.slope).round() as i64;
        TimeUs(scaled + self.intercept_us)
    }

    pub fn ghost_to_host(&self, ghost_time_us: TimeUs) -> i64 {
        let shifted = (ghost_time_us.0 - self.intercept_us) as f64;
        (shifted / self.slope).round() as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeline_bijection_120_bpm_roundtrip() {
        let timeline = Timeline {
            tempo: Some(Tempo::from_bpm(120.0)), // 1 beat = 500,000 us
            beat_origin: Beats(4 * MICROBEATS_PER_BEAT),
            time_origin_us: TimeUs(1_000_000),
        };

        let tempo = timeline.tempo.unwrap();
        assert_eq!(tempo.micros_per_beat, 500_000);
        assert!((tempo.bpm() - 120.0).abs() < 1e-6);

        // At time_origin_us + 1,500,000 us (3 beats later) -> beat 7.0
        let t = TimeUs(2_500_000);
        let b = timeline.to_beats(t);
        assert_eq!(b, Beats(7 * MICROBEATS_PER_BEAT));
        assert_eq!(timeline.from_beats(b), t);

        // Negative offset before origin: time_origin_us - 250,000 us (-0.5 beat) -> beat 3.5
        let t_before = TimeUs(750_000);
        let b_before = timeline.to_beats(t_before);
        assert_eq!(b_before, Beats(3_500_000));
        assert_eq!(timeline.from_beats(b_before), t_before);
    }

    #[test]
    fn ghost_xform_converts_host_and_ghost_time_with_drift() {
        let xform = GhostXForm {
            slope: 1.0001,
            intercept_us: 500_000,
        };
        let host = 10_000_000_i64;
        let ghost = xform.host_to_ghost(host);
        // 10_000_000 * 1.0001 + 500_000 = 10_001_000 + 500_000 = 10_501_000
        assert_eq!(ghost, TimeUs(10_501_000));
        assert_eq!(xform.ghost_to_host(ghost), host);
    }

    // Memory: mem_1Chc6NFZiiBVWEyFavb9Eg
    #[test]
    fn free_time_timeline_deserializes_null_or_missing_tempo_and_preserves_ladyland_wire_json() {
        let ladyland_json =
            r#"{"tempo":{"micros_per_beat":500000},"beat_origin":0,"time_origin_us":1000000}"#;
        let parsed_bpm: Timeline = serde_json::from_str(ladyland_json).unwrap();
        assert_eq!(
            parsed_bpm.tempo,
            Some(Tempo {
                micros_per_beat: 500_000
            })
        );
        assert!(parsed_bpm.is_valid());
        assert_eq!(
            parsed_bpm.beat_at(TimeUs(1_500_000)),
            Some(Beats(1_000_000))
        );

        let free_null_json = r#"{"tempo":null,"beat_origin":0,"time_origin_us":2000000}"#;
        let parsed_free: Timeline = serde_json::from_str(free_null_json).unwrap();
        assert_eq!(parsed_free, Timeline::real_time(TimeUs(2_000_000)));
        assert!(parsed_free.is_valid());
        assert_eq!(parsed_free.beat_at(TimeUs(3_500_000)), None);
        assert_eq!(parsed_free.to_beats(TimeUs(3_500_000)), Beats(0));

        let free_minimal_json = r#"{"time_origin_us":3000000}"#;
        let parsed_minimal: Timeline = serde_json::from_str(free_minimal_json).unwrap();
        assert_eq!(parsed_minimal, Timeline::real_time(TimeUs(3_000_000)));
    }
}
