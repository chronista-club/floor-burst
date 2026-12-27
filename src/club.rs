//! `ClubBlueprint` & `FieldEntity` — KDL による置き換え可能なハコ（`club`）定義と、
//! `playhead_time_us` 基準の 3D シーン状態評価（純粋計算 `evaluate_scene`）。
//!
//! 仕様: `docs/spec/02-pluggable-club-blueprint.md`
//! 設計: `docs/design/02-club-3d-viewer.md`
//! アクション: `mem_1ChYxxosvCqYLVQsM9dS2z`

use std::collections::BTreeMap;

use club_kdl::{Document, Node, Value};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::state::TimedSlotValue;
use crate::timeline::{MICROBEATS_PER_BEAT, TimeUs, Timeline};

pub const CLUB_BLUEPRINT_SLOT: &str = ".club";

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ClubError {
    #[error("KDL parse error: {0}")]
    KdlParse(String),
    #[error("missing root 'club' node in blueprint")]
    MissingClubRoot,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AmbientSpec {
    pub color: String,
    pub fog_density: f64,
}

impl Default for AmbientSpec {
    fn default() -> Self {
        Self {
            color: "#060812".to_string(),
            fog_density: 0.015,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraRigSpec {
    pub id: String,
    pub pos: [f64; 3],
    pub target: [f64; 3],
    pub fov: f64,
    pub orbit_speed: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelSpec {
    pub asset: Option<String>,
    pub primitive: String,
    pub size: [f64; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TransformSpec {
    pub pos: [f64; 3],
    pub rot: [f64; 3],
    pub scale: [f64; 3],
}

impl Default for TransformSpec {
    fn default() -> Self {
        Self {
            pos: [0.0, 0.0, 0.0],
            rot: [0.0, 0.0, 0.0],
            scale: [1.0, 1.0, 1.0],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShaderSpec {
    pub kind: String,
    pub metal_path: Option<String>,
    pub base_color: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LightSpec {
    pub kind: String,
    pub intensity: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FieldEntity {
    pub id: String,
    pub model: ModelSpec,
    pub transform: TransformSpec,
    pub shader: ShaderSpec,
    pub light: Option<LightSpec>,
    pub bind_slot: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClubBlueprint {
    pub name: String,
    pub owner: String,
    pub ambient: AmbientSpec,
    pub cameras: Vec<CameraRigSpec>,
    pub entities: Vec<FieldEntity>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EvaluatedCamera {
    pub id: String,
    pub pos: [f64; 3],
    pub target: [f64; 3],
    pub fov: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EvaluatedEntity {
    pub id: String,
    pub asset: Option<String>,
    pub primitive: String,
    pub size: [f64; 3],
    pub pos: [f64; 3],
    pub rot: [f64; 3],
    pub scale: [f64; 3],
    pub shader_kind: String,
    pub metal_path: Option<String>,
    pub color: String,
    pub emissive_intensity: f64,
    pub light_kind: Option<String>,
    pub light_intensity: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EvaluatedSceneFrame {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(default)]
    pub divers: Vec<crate::presence::EvaluatedDiver>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_self: Option<bool>,
    pub club_name: String,
    pub owner: String,
    pub ambient: AmbientSpec,
    pub playhead_time_us: i64,
    #[serde(default)]
    pub elapsed_sec: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tempo_bpm: Option<f64>,
    pub beat: f64,
    pub beat_phase: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub energy: Option<crate::signals::EnergySignal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pulse: Option<crate::signals::PulseSignal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cue: Option<crate::signals::CueSignal>,
    pub active_camera: EvaluatedCamera,
    pub entities: Vec<EvaluatedEntity>,
}

fn value_as_f64(val: &Value<'_>) -> Option<f64> {
    val.as_float()
        .or_else(|| val.as_integer().map(|i| i as f64))
}

fn prop_str(node: &Node<'_>, key: &str) -> Option<String> {
    node.prop(key).and_then(|v| v.as_string()).map(String::from)
}

fn prop_f64(node: &Node<'_>, key: &str, default: f64) -> f64 {
    node.prop(key).and_then(value_as_f64).unwrap_or(default)
}

fn parse_vec3(raw: Option<&str>, default: [f64; 3]) -> [f64; 3] {
    let Some(s) = raw else {
        return default;
    };
    let nums: Vec<f64> = s
        .split([',', ' '])
        .filter(|part| !part.trim().is_empty())
        .filter_map(|part| part.trim().parse::<f64>().ok())
        .collect();
    if nums.len() >= 3 {
        [nums[0], nums[1], nums[2]]
    } else {
        default
    }
}

impl ClubBlueprint {
    pub fn parse_kdl(src: &str) -> Result<Self, ClubError> {
        let doc = Document::parse(src).map_err(|e| ClubError::KdlParse(e.to_string()))?;
        let club_node = doc
            .as_node()
            .child("club")
            .ok_or(ClubError::MissingClubRoot)?;

        let name = club_node
            .arg(0)
            .and_then(|v| v.as_string())
            .unwrap_or("unnamed-club")
            .to_string();
        let owner = prop_str(club_node, "owner").unwrap_or_else(|| "chronista".to_string());

        let ambient = if let Some(amb) = club_node.child("ambient") {
            AmbientSpec {
                color: prop_str(amb, "color").unwrap_or_else(|| "#060812".to_string()),
                fog_density: prop_f64(amb, "fog-density", 0.015),
            }
        } else {
            AmbientSpec::default()
        };

        let mut cameras = Vec::new();
        for cam_node in club_node.children_named("camera") {
            let id = cam_node
                .arg(0)
                .and_then(|v| v.as_string())
                .unwrap_or("default")
                .to_string();
            let pos = parse_vec3(
                cam_node.prop("pos").and_then(|v| v.as_string()),
                [0.0, 4.5, 11.0],
            );
            let target = parse_vec3(
                cam_node.prop("target").and_then(|v| v.as_string()),
                [0.0, 1.2, -3.0],
            );
            let fov = prop_f64(cam_node, "fov", 55.0);
            let orbit_speed = prop_f64(cam_node, "orbit-speed", 0.0);
            cameras.push(CameraRigSpec {
                id,
                pos,
                target,
                fov,
                orbit_speed,
            });
        }

        let mut entities = Vec::new();
        for ent_node in club_node.children_named("entity") {
            let id = ent_node
                .arg(0)
                .and_then(|v| v.as_string())
                .unwrap_or("entity")
                .to_string();

            let model = if let Some(m) = ent_node.child("model") {
                ModelSpec {
                    asset: prop_str(m, "asset"),
                    primitive: prop_str(m, "primitive")
                        .or_else(|| prop_str(m, "fallback-primitive"))
                        .unwrap_or_else(|| "box".to_string()),
                    size: parse_vec3(m.prop("size").and_then(|v| v.as_string()), [1.0, 1.0, 1.0]),
                }
            } else {
                ModelSpec {
                    asset: None,
                    primitive: "box".to_string(),
                    size: [1.0, 1.0, 1.0],
                }
            };

            let transform = if let Some(t) = ent_node.child("transform") {
                TransformSpec {
                    pos: parse_vec3(t.prop("pos").and_then(|v| v.as_string()), [0.0, 0.0, 0.0]),
                    rot: parse_vec3(t.prop("rot").and_then(|v| v.as_string()), [0.0, 0.0, 0.0]),
                    scale: parse_vec3(t.prop("scale").and_then(|v| v.as_string()), [1.0, 1.0, 1.0]),
                }
            } else {
                TransformSpec::default()
            };

            let shader = if let Some(s) = ent_node.child("shader") {
                ShaderSpec {
                    kind: prop_str(s, "kind").unwrap_or_else(|| "standard".to_string()),
                    metal_path: prop_str(s, "metal"),
                    base_color: prop_str(s, "base-color").unwrap_or_else(|| "#ffffff".to_string()),
                }
            } else {
                ShaderSpec {
                    kind: "standard".to_string(),
                    metal_path: None,
                    base_color: "#ffffff".to_string(),
                }
            };

            let light = ent_node.child("light").map(|l| LightSpec {
                kind: prop_str(l, "kind").unwrap_or_else(|| "omni".to_string()),
                intensity: prop_f64(l, "intensity", 1.0),
            });

            let bind_slot = ent_node
                .child("bind")
                .and_then(|b| prop_str(b, "slot"))
                .or_else(|| prop_str(ent_node, "bind-slot"));

            entities.push(FieldEntity {
                id,
                model,
                transform,
                shader,
                light,
                bind_slot,
            });
        }

        Ok(Self {
            name,
            owner,
            ambient,
            cameras,
            entities,
        })
    }
}

/// 純粋関数（calculations）:
/// `ClubBlueprint` × `Timeline` × `playhead_time_us` × `TimedStateBuffer` の最新状態から、
/// 3D 描画スレッドが描くべき 1 フレームの完全な状態 `EvaluatedSceneFrame` を導出する。
pub fn evaluate_scene(
    blueprint: &ClubBlueprint,
    timeline: &Timeline,
    playhead_time_us: TimeUs,
    slots: &BTreeMap<String, TimedSlotValue>,
) -> EvaluatedSceneFrame {
    let (energy, pulse, cue) = crate::signals::extract_signals(slots);
    let elapsed_sec = ((i128::from(playhead_time_us.0) - i128::from(timeline.time_origin_us.0))
        as f64)
        / 1_000_000.0;
    let tempo_bpm = pulse.as_ref().and_then(|p| p.bpm).or_else(|| {
        timeline
            .tempo
            .filter(|t| t.micros_per_beat > 0)
            .map(|t| t.bpm())
    });

    let (beat, beat_phase) = if let Some(p) = &pulse
        && let Some(bpm) = p.bpm
    {
        let b = if let Some(sb) = p.story_beat {
            if p.playing {
                let pulse_at = p.at_time_us.unwrap_or(playhead_time_us.0);
                let dt_sec =
                    ((i128::from(playhead_time_us.0) - i128::from(pulse_at)) as f64) / 1_000_000.0;
                sb + dt_sec * (bpm / 60.0)
            } else {
                sb
            }
        } else {
            let origin_beat = (timeline.beat_origin.0 as f64) / (MICROBEATS_PER_BEAT as f64);
            origin_beat + elapsed_sec * (bpm / 60.0)
        };
        (b, b.rem_euclid(1.0))
    } else if let Some(beats_micro) = timeline.beat_at(playhead_time_us) {
        let b = (beats_micro.0 as f64) / (MICROBEATS_PER_BEAT as f64);
        (b, b.rem_euclid(1.0))
    } else {
        // Free-Time: calm continuous real-time breathing phase without a fake BPM counter
        (0.0, (elapsed_sec * 1.25).rem_euclid(1.0))
    };

    // 1. Resolve active camera rig from `camera` slot (or fallback to first camera)
    let requested_cam_id = slots.get("camera").and_then(|entry| {
        entry
            .value
            .get("rig")
            .and_then(|v| v.as_str())
            .or_else(|| entry.value.as_str())
    });

    let cam_spec = requested_cam_id
        .and_then(|id| blueprint.cameras.iter().find(|c| c.id == id))
        .or_else(|| blueprint.cameras.first())
        .cloned()
        .unwrap_or(CameraRigSpec {
            id: "default".to_string(),
            pos: [0.0, 4.5, 11.0],
            target: [0.0, 1.2, -3.0],
            fov: 55.0,
            orbit_speed: 0.0,
        });

    let active_camera = if cam_spec.orbit_speed.abs() > 1e-6 {
        let orbit_driver = if tempo_bpm.is_some() {
            beat.max(0.0)
        } else {
            elapsed_sec.max(0.0) * 1.5
        };
        let angle = orbit_driver * cam_spec.orbit_speed;
        let dx = cam_spec.pos[0] - cam_spec.target[0];
        let dz = cam_spec.pos[2] - cam_spec.target[2];
        let cos_a = angle.cos();
        let sin_a = angle.sin();
        EvaluatedCamera {
            id: cam_spec.id,
            pos: [
                cam_spec.target[0] + dx * cos_a - dz * sin_a,
                cam_spec.pos[1],
                cam_spec.target[2] + dx * sin_a + dz * cos_a,
            ],
            target: cam_spec.target,
            fov: cam_spec.fov,
        }
    } else {
        EvaluatedCamera {
            id: cam_spec.id,
            pos: cam_spec.pos,
            target: cam_spec.target,
            fov: cam_spec.fov,
        }
    };

    // Passive resonance from `.energy` & `.cue` (overridden whenever DarkNight / Feeder sets explicit entity slot intensity)
    let energy_boost = energy.as_ref().map_or(0.0, |e| e.rms * 1.6 + e.peak * 0.55);
    let (cue_scale, cue_flash) = if let Some(c) = &cue {
        let raw_age_us =
            i128::from(playhead_time_us.0) - i128::from(c.at_time_us.unwrap_or(playhead_time_us.0));
        let age_sec = (raw_age_us.max(0) as f64) / 1_000_000.0;
        match c.kind.as_str() {
            "blackout" => (0.12, 0.0),
            "break" => (0.55, 0.25 * (-age_sec * 2.5).exp()),
            "drop" | "downbeat" => (1.0, 1.15 * (-age_sec * 3.0).exp()),
            _ => (1.0, 0.45 * (-age_sec * 3.0).exp()),
        }
    } else {
        (1.0, 0.0)
    };

    // 2. Evaluate each FieldEntity against its bound slot and current beat_phase / resonance
    let mut entities = Vec::with_capacity(blueprint.entities.len());
    for ent in &blueprint.entities {
        let mut pos = ent.transform.pos;
        let mut rot = ent.transform.rot;
        let mut scale = ent.transform.scale;
        let mut color = ent.shader.base_color.clone();
        let mut emissive_intensity =
            (1.0 + (1.0 - beat_phase) * 0.35 + energy_boost + cue_flash) * cue_scale;
        let base_light = ent.light.as_ref().map(|l| l.intensity).unwrap_or(0.0);
        let mut light_intensity =
            base_light * (1.0 + energy_boost * 0.6 + cue_flash * 0.5) * cue_scale;

        if let Some(slot_name) = &ent.bind_slot
            && let Some(slot_entry) = slots.get(slot_name)
        {
            let val = &slot_entry.value;
            if let Some(c) = val
                .get("color")
                .or_else(|| val.get("light"))
                .and_then(|v| v.as_str())
            {
                color = c.to_string();
            }
            if let Some(inten) = val
                .get("intensity")
                .or_else(|| val.get("energy"))
                .and_then(|v| v.as_f64())
            {
                light_intensity = inten;
                emissive_intensity = inten;
            }
            if let Some(ry) = val.get("rot_y").and_then(|v| v.as_f64()) {
                rot[1] = ry;
            }
            if let Some(pulse) = val.get("pulse").and_then(|v| v.as_f64()) {
                let factor = 1.0 + pulse * (1.0 - beat_phase) * 0.3;
                scale = [scale[0] * factor, scale[1] * factor, scale[2] * factor];
            }
            if let Some(arr) = val.get("pos").and_then(|v| v.as_array())
                && arr.len() >= 3
                && let (Some(x), Some(y), Some(z)) =
                    (arr[0].as_f64(), arr[1].as_f64(), arr[2].as_f64())
            {
                pos = [x, y, z];
            }
        } else if energy_boost > 0.05 {
            // Subtle organic scale breath when driven purely by live audio energy
            let factor = 1.0 + (energy_boost * 0.06).min(0.18);
            scale = [scale[0] * factor, scale[1] * factor, scale[2] * factor];
        }

        entities.push(EvaluatedEntity {
            id: ent.id.clone(),
            asset: ent.model.asset.clone(),
            primitive: ent.model.primitive.clone(),
            size: ent.model.size,
            pos,
            rot,
            scale,
            shader_kind: ent.shader.kind.clone(),
            metal_path: ent.shader.metal_path.clone(),
            color,
            emissive_intensity,
            light_kind: ent.light.as_ref().map(|l| l.kind.clone()),
            light_intensity,
        });
    }

    EvaluatedSceneFrame {
        field: None,
        divers: vec![],
        follow_self: None,
        club_name: blueprint.name.clone(),
        owner: blueprint.owner.clone(),
        ambient: blueprint.ambient.clone(),
        playhead_time_us: playhead_time_us.0,
        elapsed_sec,
        tempo_bpm,
        beat,
        beat_phase,
        energy,
        pulse,
        cue,
        active_camera,
        entities,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::Beats;
    use serde_json::json;

    const SAMPLE_UNDERGROUND_KDL: &str = r##"
        club "mako-underground" owner="mako" {
            ambient color="#050711" fog-density=0.025

            camera "wide" pos="0.0, 5.0, 12.0" target="0.0, 1.2, -3.0" fov=55.0 orbit-speed=0.0
            camera "drop-zoom" pos="0.0, 2.0, 4.5" target="0.0, 1.5, -3.0" fov=40.0 orbit-speed=0.0

            entity "floor-grid" {
                model primitive="plane" size="20.0, 0.1, 20.0"
                transform pos="0.0, 0.0, 0.0"
                shader kind="cyber-grid" metal="shaders/floor_grid.metal" base-color="#0d1b2a"
                bind slot="floor"
            }

            entity "dj-monolith" {
                model asset="assets/dj_monolith.usdz" primitive="box" size="2.8, 2.2, 1.2"
                transform pos="0.0, 1.1, -3.5" rot="0.0, 15.0, 0.0" scale="1.0, 1.0, 1.0"
                shader kind="holo-core" metal="shaders/holo_core.metal" base-color="#1b263b"
                light kind="spot" intensity=2.5
                bind slot="stage"
            }
        }
    "##;

    #[test]
    fn parse_kdl_extracts_club_cameras_and_composable_entities() {
        let bp = ClubBlueprint::parse_kdl(SAMPLE_UNDERGROUND_KDL)
            .expect("KDL blueprint should parse cleanly");
        assert_eq!(bp.name, "mako-underground");
        assert_eq!(bp.owner, "mako");
        assert_eq!(bp.ambient.color, "#050711");
        assert_eq!(bp.cameras.len(), 2);
        assert_eq!(bp.cameras[1].id, "drop-zoom");
        assert_eq!(bp.cameras[1].fov, 40.0);

        assert_eq!(bp.entities.len(), 2);
        let mono = &bp.entities[1];
        assert_eq!(mono.id, "dj-monolith");
        assert_eq!(mono.model.asset.as_deref(), Some("assets/dj_monolith.usdz"));
        assert_eq!(mono.model.primitive, "box");
        assert_eq!(mono.transform.pos, [0.0, 1.1, -3.5]);
        assert_eq!(
            mono.shader.metal_path.as_deref(),
            Some("shaders/holo_core.metal")
        );
        assert_eq!(mono.bind_slot.as_deref(), Some("stage"));
    }

    #[test]
    fn evaluate_scene_applies_bound_slots_camera_switch_and_beat_phase() {
        let bp = ClubBlueprint::parse_kdl(SAMPLE_UNDERGROUND_KDL).unwrap();
        let timeline = Timeline::with_bpm(120.0, TimeUs(1_000_000));

        let mut slots = BTreeMap::new();
        slots.insert(
            "camera".to_string(),
            TimedSlotValue {
                rev: 1,
                at_time_us: TimeUs(1_500_000),
                at_beats: Beats(MICROBEATS_PER_BEAT),
                value: json!({ "rig": "drop-zoom" }),
            },
        );
        slots.insert(
            "stage".to_string(),
            TimedSlotValue {
                rev: 2,
                at_time_us: TimeUs(1_500_000),
                at_beats: Beats(MICROBEATS_PER_BEAT),
                value: json!({
                    "color": "#ffd700",
                    "intensity": 4.5,
                    "rot_y": 45.0,
                }),
            },
        );

        // Evaluate at t = 1_625_000 us -> beat 1.25 (beat_phase = 0.25)
        let frame = evaluate_scene(&bp, &timeline, TimeUs(1_625_000), &slots);
        assert_eq!(frame.club_name, "mako-underground");
        assert!((frame.beat - 1.25).abs() < 1e-6);
        assert!((frame.beat_phase - 0.25).abs() < 1e-6);
        assert_eq!(frame.active_camera.id, "drop-zoom");
        assert_eq!(frame.active_camera.fov, 40.0);

        let mono = frame
            .entities
            .iter()
            .find(|e| e.id == "dj-monolith")
            .unwrap();
        assert_eq!(mono.color, "#ffd700");
        assert!((mono.light_intensity - 4.5).abs() < 1e-6);
        assert!((mono.rot[1] - 45.0).abs() < 1e-6);
    }

    #[test]
    fn repo_sample_clubs_parse_and_produce_distinct_replaceable_scenes() {
        let underground_kdl = include_str!("../clubs/underground-floor.kdl");
        let arena_kdl = include_str!("../clubs/live-arena.kdl");

        let underground =
            ClubBlueprint::parse_kdl(underground_kdl).expect("underground-floor.kdl should parse");
        let arena = ClubBlueprint::parse_kdl(arena_kdl).expect("live-arena.kdl should parse");

        assert_eq!(underground.name, "mako-underground");
        assert_eq!(arena.name, "starlight-arena");
        assert_ne!(underground.entities.len(), arena.entities.len());

        let timeline = Timeline::with_bpm(128.0, TimeUs(1_000_000));
        let slots = BTreeMap::new();

        let frame_u = evaluate_scene(&underground, &timeline, TimeUs(1_000_000), &slots);
        let frame_a = evaluate_scene(&arena, &timeline, TimeUs(1_000_000), &slots);
        assert_eq!(frame_u.club_name, "mako-underground");
        assert_eq!(frame_a.club_name, "starlight-arena");
        assert!(frame_u.entities.iter().any(|e| e.id == "dj-monolith"));
        assert!(frame_a.entities.iter().any(|e| e.id == "star-crest"));
    }

    // Memory: mem_1ChaorEGt2HqhwC65GagKc
    #[test]
    fn evaluated_scene_frame_omits_follow_self_by_default_and_serializes_when_set() {
        let bp = ClubBlueprint::parse_kdl(SAMPLE_UNDERGROUND_KDL).unwrap();
        let timeline = Timeline::with_bpm(128.0, TimeUs(1_000_000));
        let mut frame = evaluate_scene(&bp, &timeline, TimeUs(1_000_000), &BTreeMap::new());
        assert_eq!(frame.follow_self, None);
        let default_json = serde_json::to_value(&frame).unwrap();
        assert!(default_json.get("follow_self").is_none());

        frame.follow_self = Some(true);
        let follow_json = serde_json::to_value(&frame).unwrap();
        assert_eq!(follow_json.get("follow_self"), Some(&json!(true)));
    }

    // Memory: mem_1Chc6NFZiiBVWEyFavb9Eg
    #[test]
    fn evaluate_scene_supports_free_time_and_resonates_with_energy_and_cue_unless_overridden() {
        use crate::signals::{CUE_SLOT, ENERGY_SLOT};

        let bp = ClubBlueprint::parse_kdl(SAMPLE_UNDERGROUND_KDL).unwrap();
        let free_tl = Timeline::real_time(TimeUs(1_000_000));
        let quiet_frame = evaluate_scene(&bp, &free_tl, TimeUs(2_500_000), &BTreeMap::new());
        assert_eq!(quiet_frame.tempo_bpm, None);
        assert!((quiet_frame.elapsed_sec - 1.5).abs() < 1e-6);
        let quiet_mono = quiet_frame
            .entities
            .iter()
            .find(|e| e.id == "dj-monolith")
            .unwrap();

        let mut energized_slots = BTreeMap::new();
        energized_slots.insert(
            ENERGY_SLOT.to_string(),
            TimedSlotValue {
                rev: 1,
                at_time_us: TimeUs(2_500_000),
                at_beats: Beats(0),
                value: json!({
                    "rms": 0.45,
                    "peak": 0.85,
                    "selected_track": 1,
                    "active_tracks": []
                }),
            },
        );
        energized_slots.insert(
            CUE_SLOT.to_string(),
            TimedSlotValue {
                rev: 2,
                at_time_us: TimeUs(2_450_000),
                at_beats: Beats(0),
                value: json!({ "kind": "drop", "label": "Drop" }),
            },
        );
        let resonant_frame = evaluate_scene(&bp, &free_tl, TimeUs(2_500_000), &energized_slots);
        let resonant_mono = resonant_frame
            .entities
            .iter()
            .find(|e| e.id == "dj-monolith")
            .unwrap();
        assert!(
            resonant_mono.emissive_intensity > quiet_mono.emissive_intensity,
            "Ladyland .energy + .cue drop should boost unspoken entity glow"
        );
        assert_eq!(
            resonant_frame.cue.as_ref().map(|c| c.kind.as_str()),
            Some("drop")
        );

        // Explicit DarkNight `stage` slot intensity takes precedence over passive resonance
        energized_slots.insert(
            "stage".to_string(),
            TimedSlotValue {
                rev: 3,
                at_time_us: TimeUs(2_500_000),
                at_beats: Beats(0),
                value: json!({ "intensity": 0.42, "color": "#101820" }),
            },
        );
        let overridden = evaluate_scene(&bp, &free_tl, TimeUs(2_500_000), &energized_slots);
        let overridden_mono = overridden
            .entities
            .iter()
            .find(|e| e.id == "dj-monolith")
            .unwrap();
        assert!((overridden_mono.light_intensity - 0.42).abs() < 1e-6);
        assert_eq!(overridden_mono.color, "#101820");

        // `.pulse.bpm` overrides `timeline.tempo` and smoothly interpolates `story_beat` over time
        let bpm_tl = Timeline::with_bpm(120.0, TimeUs(1_000_000));
        let mut pulse_slots = BTreeMap::new();
        pulse_slots.insert(
            crate::signals::PULSE_SLOT.to_string(),
            TimedSlotValue {
                rev: 4,
                at_time_us: TimeUs(2_000_000),
                at_beats: Beats(0),
                value: json!({ "bpm": 60.0, "playing": true, "story_beat": 10.0 }),
            },
        );
        // 0.5s after 2_000_000 at 60 BPM -> story_beat advances from 10.0 to 10.5!
        let pulsed = evaluate_scene(&bp, &bpm_tl, TimeUs(2_500_000), &pulse_slots);
        assert_eq!(pulsed.tempo_bpm, Some(60.0));
        assert!((pulsed.beat - 10.5).abs() < 1e-6);
        assert!((pulsed.beat_phase - 0.5).abs() < 1e-6);
    }
}
