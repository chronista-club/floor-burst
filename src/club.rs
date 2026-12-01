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
    #[serde(default)]
    pub divers: Vec<crate::presence::EvaluatedDiver>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_self: Option<bool>,
    pub club_name: String,
    pub owner: String,
    pub ambient: AmbientSpec,
    pub playhead_time_us: i64,
    pub beat: f64,
    pub beat_phase: f64,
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
    let beats_micro = timeline.to_beats(playhead_time_us).0;
    let beat = (beats_micro as f64) / (MICROBEATS_PER_BEAT as f64);
    let beat_phase = beat.rem_euclid(1.0);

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
        let angle = beat.max(0.0) * cam_spec.orbit_speed;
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

    // 2. Evaluate each FieldEntity against its bound slot and current beat_phase
    let mut entities = Vec::with_capacity(blueprint.entities.len());
    for ent in &blueprint.entities {
        let mut pos = ent.transform.pos;
        let mut rot = ent.transform.rot;
        let mut scale = ent.transform.scale;
        let mut color = ent.shader.base_color.clone();
        let mut emissive_intensity = 1.0 + (1.0 - beat_phase) * 0.35;
        let mut light_intensity = ent.light.as_ref().map(|l| l.intensity).unwrap_or(0.0);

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
        divers: vec![],
        follow_self: None,
        club_name: blueprint.name.clone(),
        owner: blueprint.owner.clone(),
        ambient: blueprint.ambient.clone(),
        playhead_time_us: playhead_time_us.0,
        beat,
        beat_phase,
        active_camera,
        entities,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::{Beats, Tempo};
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
        let timeline = Timeline {
            tempo: Tempo::from_bpm(120.0), // 500_000 us per beat
            beat_origin: Beats(0),
            time_origin_us: TimeUs(1_000_000),
        };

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

        let timeline = Timeline {
            tempo: Tempo::from_bpm(128.0),
            beat_origin: Beats(0),
            time_origin_us: TimeUs(1_000_000),
        };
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
        let timeline = Timeline {
            tempo: Tempo::from_bpm(128.0),
            beat_origin: Beats(0),
            time_origin_us: TimeUs(1_000_000),
        };
        let mut frame = evaluate_scene(&bp, &timeline, TimeUs(1_000_000), &BTreeMap::new());
        assert_eq!(frame.follow_self, None);
        let default_json = serde_json::to_value(&frame).unwrap();
        assert!(default_json.get("follow_self").is_none());

        frame.follow_self = Some(true);
        let follow_json = serde_json::to_value(&frame).unwrap();
        assert_eq!(follow_json.get("follow_self"), Some(&json!(true)));
    }
}
