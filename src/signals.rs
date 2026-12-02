//! 共鳴・アイコンタクト用標準シグナル（`.energy` / `.pulse` / `.cue`）。
//! `Ladyland`（音の楽器）と `DarkNight`（空間演奏楽器）および `BurstViewer` が実時間 `TimeUs` 上で共有する。
//! Memory: `mem_1Chc2LeUbgKnpuJuTPTF3C`, `mem_1Chc2Lvnca1WCLC3CwEk6h`, `mem_1Chc6NFZiiBVWEyFavb9Eg`

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};

use crate::state::TimedSlotValue;

pub const ENERGY_SLOT: &str = ".energy";
pub const PULSE_SLOT: &str = ".pulse";
pub const CUE_SLOT: &str = ".cue";

fn de_f64_or_zero<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    Ok(Option::<f64>::deserialize(deserializer)?.unwrap_or(0.0))
}

fn de_string_or_empty<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackEnergy {
    #[serde(default)]
    pub track: usize,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub name: String,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub level: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EnergySignal {
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub rms: f64,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub peak: f64,
    #[serde(default)]
    pub selected_track: usize,
    #[serde(default)]
    pub active_tracks: Vec<TrackEnergy>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PulseSignal {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bpm: Option<f64>,
    #[serde(default)]
    pub playing: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub story_beat: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_time_us: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CueSignal {
    pub kind: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_time_us: Option<i64>,
}

fn clamp_unit(v: f64) -> f64 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// 純粋関数（calculations）: `TimedStateBuffer` の現在スロットから `.energy` / `.pulse` / `.cue` を抽出し、
/// 非有限値や範囲外の数値を安全に正規化する。
pub fn extract_signals(
    slots: &BTreeMap<String, TimedSlotValue>,
) -> (Option<EnergySignal>, Option<PulseSignal>, Option<CueSignal>) {
    let energy = slots.get(ENERGY_SLOT).and_then(|entry| {
        let mut sig: EnergySignal = serde_json::from_value(entry.value.clone()).ok()?;
        sig.rms = clamp_unit(sig.rms);
        sig.peak = clamp_unit(sig.peak);
        for tr in &mut sig.active_tracks {
            tr.level = clamp_unit(tr.level);
        }
        Some(sig)
    });

    let pulse = slots.get(PULSE_SLOT).and_then(|entry| {
        let mut sig: PulseSignal = serde_json::from_value(entry.value.clone()).ok()?;
        sig.bpm = sig
            .bpm
            .filter(|b| b.is_finite() && (1.0..=1000.0).contains(b));
        sig.story_beat = sig.story_beat.filter(|b| b.is_finite());
        sig.at_time_us = Some(entry.at_time_us.0);
        Some(sig)
    });

    let cue = slots.get(CUE_SLOT).and_then(|entry| {
        let mut sig: CueSignal = serde_json::from_value(entry.value.clone()).ok()?;
        if sig.label.is_empty() {
            sig.label = sig.kind.clone();
        }
        sig.at_time_us = Some(entry.at_time_us.0);
        Some(sig)
    });

    (energy, pulse, cue)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::{Beats, TimeUs};
    use serde_json::json;

    // Memory: mem_1Chc6NFZiiBVWEyFavb9Eg
    #[test]
    fn ladyland_energy_pulse_and_cue_payloads_parse_and_sanitize_nonfinite_values() {
        let mut slots = BTreeMap::new();
        slots.insert(
            ENERGY_SLOT.to_string(),
            TimedSlotValue {
                rev: 1,
                at_time_us: TimeUs(1_250_000),
                at_beats: Beats(0),
                value: json!({
                    "rms": 0.24,
                    "peak": 1.4,
                    "selected_track": 1,
                    "active_tracks": [
                        { "track": 1, "name": "Madrid (Bass)", "level": 0.65, "color": "#00D4FF" },
                        { "track": 2, "name": null, "level": -0.3, "color": null }
                    ]
                }),
            },
        );
        slots.insert(
            PULSE_SLOT.to_string(),
            TimedSlotValue {
                rev: 2,
                at_time_us: TimeUs(1_250_000),
                at_beats: Beats(0),
                value: json!({
                    "bpm": 124.0,
                    "playing": true,
                    "story_beat": 4.25
                }),
            },
        );
        slots.insert(
            CUE_SLOT.to_string(),
            TimedSlotValue {
                rev: 3,
                at_time_us: TimeUs(1_500_000),
                at_beats: Beats(0),
                value: json!({
                    "kind": "drop",
                    "label": null
                }),
            },
        );

        let (energy, pulse, cue) = extract_signals(&slots);
        let energy = energy.expect("energy signal should parse");
        assert!((energy.rms - 0.24).abs() < 1e-9);
        assert!((energy.peak - 1.0).abs() < 1e-9, "peak > 1.0 clamps to 1.0");
        assert_eq!(energy.selected_track, 1);
        assert_eq!(energy.active_tracks.len(), 2);
        assert_eq!(energy.active_tracks[0].color.as_deref(), Some("#00D4FF"));
        assert_eq!(
            energy.active_tracks[1].level, 0.0,
            "negative level clamps to 0.0"
        );

        let pulse = pulse.expect("pulse signal should parse");
        assert_eq!(pulse.bpm, Some(124.0));
        assert!(pulse.playing);
        assert_eq!(pulse.story_beat, Some(4.25));
        assert_eq!(pulse.at_time_us, Some(1_250_000));

        let cue = cue.expect("cue signal should parse");
        assert_eq!(cue.kind, "drop");
        assert_eq!(cue.label, "drop", "null label falls back to kind");
        assert_eq!(cue.at_time_us, Some(1_500_000));

        // JSON-serialized NaN/Inf becomes null; must sanitize to 0.0 without dropping `.energy`!
        slots.insert(
            ENERGY_SLOT.to_string(),
            TimedSlotValue {
                rev: 4,
                at_time_us: TimeUs(2_000_000),
                at_beats: Beats(0),
                value: json!({
                    "rms": null,
                    "peak": 0.5,
                    "active_tracks": [{ "track": 1 }]
                }),
            },
        );
        let (null_rms_energy, _, _) = extract_signals(&slots);
        let null_rms_energy = null_rms_energy.expect("null rms must not drop energy slot");
        assert_eq!(null_rms_energy.rms, 0.0);
        assert_eq!(null_rms_energy.peak, 0.5);
        assert_eq!(null_rms_energy.active_tracks[0].level, 0.0);

        // Free-time pulse with null bpm and negative/zero bpm sanitization
        slots.insert(
            PULSE_SLOT.to_string(),
            TimedSlotValue {
                rev: 5,
                at_time_us: TimeUs(2_000_000),
                at_beats: Beats(0),
                value: json!({ "bpm": -10.0, "playing": false, "story_beat": null }),
            },
        );
        let (_, free_pulse, _) = extract_signals(&slots);
        assert_eq!(free_pulse.unwrap().bpm, None);
    }
}
