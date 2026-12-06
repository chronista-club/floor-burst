//! Shared 24-bit / 48kHz club synth & demo Diver orbit fixtures used by both CLI (`demo` / `feed`)
//! and the App Sandbox Built-in Club Demo (`src/ffi.rs`).

use std::f64::consts::PI;

use crate::audio::S24_MAX;
use crate::presence::EvaluatedDiver;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemoDiverNaming {
    /// CLI `demo` / `--record` naming (`demo-0001`..`demo-0003`)
    CliFixture,
    /// Built-in App Demo naming (`you (demo)`, `diver-02`, `diver-03`)
    BuiltInApp,
}

/// Synthesizes one 24-bit stereo frame (`-S24_MAX..=S24_MAX`) of the 4-on-the-floor club loop
/// (punchy pitch-envelope kick + FM off-beat hi-hat + 16th-note acid arp + stereo detuned chord).
pub fn synthesize_club_frame_s24(
    beat_pos: f64,
    time_in_beat_sec: f64,
    beat_index: u32,
    arena_section: bool,
    master_fade: f64,
) -> (i32, i32) {
    let kick_env = (-time_in_beat_sec * 13.5).exp();
    let kick_freq = 46.0 + 99.0 * (-time_in_beat_sec * 38.0).exp();
    let kick = (2.0 * PI * kick_freq * time_in_beat_sec).sin() * kick_env * 0.52;

    let fract = beat_pos.fract();
    let hat = if fract >= 0.5 {
        let hat_t = (fract - 0.5) * 0.46875;
        let hat_env = (-hat_t * 45.0).exp();
        let m1 = (2.0 * PI * 3410.0 * time_in_beat_sec).sin();
        let m2 = (2.0 * PI * 5870.0 * time_in_beat_sec + m1 * 2.3).sin();
        let m3 = (2.0 * PI * 8190.0 * time_in_beat_sec + m2 * 1.9).sin();
        m3 * hat_env * 0.14
    } else {
        0.0
    };

    let step_16th = ((fract * 4.0).floor() as usize) % 4;
    let step_fract = (fract * 4.0).fract();
    let arp_env = (1.0 - step_fract * 0.75).max(0.1);
    let arp_notes = if !arena_section {
        [110.0, 130.81, 164.81, 220.0]
    } else {
        [146.83, 185.00, 220.0, 293.66]
    };
    let arp_freq = arp_notes[step_16th];
    let arp = ((2.0 * PI * arp_freq * time_in_beat_sec).sin() * 1.6).tanh() * arp_env * 0.18;

    let chord_freqs: [f64; 3] = match (arena_section, beat_index % 4) {
        (false, 0 | 1) => [220.0, 261.63, 329.63],
        (false, _) => [174.61, 220.0, 261.63],
        (true, 0 | 1) => [293.66, 369.99, 440.0],
        (true, _) => [329.63, 415.30, 493.88],
    };
    let stab_env = (1.0 - (fract * 0.80)).max(0.20);
    let mut left_chord = 0.0;
    let mut right_chord = 0.0;
    for (i, &freq) in chord_freqs.iter().enumerate() {
        let detune = 1.0 + (i as f64 - 1.0) * 0.002;
        left_chord += (2.0 * PI * freq * time_in_beat_sec).sin();
        right_chord += (2.0 * PI * (freq * detune) * time_in_beat_sec).sin();
    }
    left_chord = (left_chord / 3.0) * stab_env * 0.25;
    right_chord = (right_chord / 3.0) * stab_env * 0.25;

    let fade = master_fade.clamp(0.0, 1.0);
    let left = (((kick + arp + hat * 0.8 + left_chord) * fade).clamp(-0.95, 0.95)
        * (S24_MAX as f64)) as i32;
    let right = (((kick + arp + hat * 1.2 + right_chord) * fade).clamp(-0.95, 0.95)
        * (S24_MAX as f64)) as i32;
    (left, right)
}

/// Evaluates the 3 sample Divers swaying on the floor at beat position `beat`.
pub fn demo_divers_at(
    beat: f64,
    self_override: Option<([f64; 3], f64)>,
    naming: DemoDiverNaming,
) -> Vec<EvaluatedDiver> {
    let t = beat * PI / 8.0;
    let stage_focus = [0.25 * t.sin(), -2.2];
    [
        (-1.5 * t.cos(), 3.0 - 0.55 * t.sin(), "#36d6ff"),
        (-0.9 * t.sin(), 3.5 + 0.75 * (1.0 - t.cos()), "#ff73c6"),
        (1.5 * t.cos(), 3.0 + 0.55 * t.sin(), "#a4ff83"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (x, z, color))| {
        let display_name = match (naming, i) {
            (DemoDiverNaming::CliFixture, _) => format!("demo-{:04}", i + 1),
            (DemoDiverNaming::BuiltInApp, 0) => "you (demo)".into(),
            (DemoDiverNaming::BuiltInApp, _) => format!("diver-{:02}", i + 1),
        };
        if i == 0
            && let Some((pos, yaw_deg)) = self_override
        {
            return EvaluatedDiver {
                diver_id: 1,
                display_name,
                identity_kind: "guest".into(),
                pos,
                yaw_deg,
                color: color.into(),
                is_self: true,
            };
        }
        let dx = stage_focus[0] - x;
        let dz = stage_focus[1] - z;
        let yaw_deg = (-dx).atan2(-dz).to_degrees();
        EvaluatedDiver {
            diver_id: i as u64 + 1,
            display_name,
            identity_kind: "guest".into(),
            pos: [x, 0.0, z],
            yaw_deg,
            color: color.into(),
            is_self: i == 0,
        }
    })
    .collect()
}
