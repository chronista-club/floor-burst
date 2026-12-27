//! Diver identity and wire types. Memory: mem_1Chabj6D7EXF5maDguFD2U, mem_1CiSKxy3htMnh6eZWZsawu
use serde::{Deserialize, Serialize};

use crate::auth::{VerifiedIdentity, sanitize_hex_color};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DiverIdentity {
    Guest { display_name: String },
    CreoId { user_id: String, handle: String },
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct JoinRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join_token: Option<String>,
}

impl std::fmt::Debug for JoinRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JoinRequest")
            .field("owner", &self.owner)
            .field("name", &self.name)
            .field("display_name", &self.display_name)
            .field("join_token", &self.join_token.as_ref().map(|_| "…"))
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DiverSnapshot {
    pub diver_id: u64,
    pub identity: DiverIdentity,
    pub pos: [f32; 3],
    pub yaw_deg: f32,
    pub color: String,
    pub seq: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PresenceRoster {
    pub rev: u64,
    pub divers: Vec<DiverSnapshot>,
}

pub(crate) struct ActiveDiver {
    pub snapshot: DiverSnapshot,
    pub token: u64,
}

#[derive(Default)]
pub(crate) struct PresenceRegistry {
    pub next_id: u64,
    pub rev: u64,
    pub divers: std::collections::BTreeMap<u64, ActiveDiver>,
}

impl PresenceRegistry {
    #[cfg(test)]
    pub fn join(&mut self, display_name: Option<String>) -> anyhow::Result<(u64, u64)> {
        self.join_verified(display_name, None)
    }

    pub fn join_verified(
        &mut self,
        requested_display_name: Option<String>,
        verified: Option<&VerifiedIdentity>,
    ) -> anyhow::Result<(u64, u64)> {
        let mut bytes = [0; 8];
        getrandom::fill(&mut bytes)
            .map_err(|e| anyhow::anyhow!("session entropy unavailable: {e}"))?;
        let token = u64::from_le_bytes(bytes).max(1);
        self.next_id += 1;
        let id = self.next_id;

        let sanitize_name = |raw: Option<String>| {
            raw.map(|s| {
                s.chars()
                    .filter(|c| !c.is_control())
                    .take(32)
                    .collect::<String>()
            })
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("guest-{id:04}"))
        };

        let identity = match verified {
            Some(v) if v.handle.is_some() => DiverIdentity::CreoId {
                user_id: v.sub.clone(),
                handle: v.handle.clone().unwrap_or_default(),
            },
            Some(v) => {
                let persona_name = v.persona.as_ref().and_then(|p| p.display_name.clone());
                DiverIdentity::Guest {
                    display_name: sanitize_name(persona_name.or(requested_display_name)),
                }
            }
            None => DiverIdentity::Guest {
                display_name: sanitize_name(requested_display_name),
            },
        };

        let palette = ["#36d6ff", "#ff73c6", "#a4ff83", "#ffcc66"];
        let color = verified
            .and_then(|v| v.persona.as_ref())
            .and_then(|p| p.color.as_deref())
            .and_then(sanitize_hex_color)
            .unwrap_or_else(|| palette[(id as usize - 1) % palette.len()].into());

        self.divers.insert(
            id,
            ActiveDiver {
                token,
                snapshot: DiverSnapshot {
                    diver_id: id,
                    identity,
                    pos: [
                        ((id - 1) % 5) as f32 * 1.3 - 2.6,
                        0.,
                        2.5 + ((id - 1) / 5 % 3) as f32,
                    ],
                    yaw_deg: 0.,
                    color,
                    seq: 0,
                },
            },
        );
        self.rev += 1;
        Ok((id, token))
    }

    pub fn roster(&self) -> PresenceRoster {
        PresenceRoster {
            rev: self.rev,
            divers: self.divers.values().map(|d| d.snapshot.clone()).collect(),
        }
    }

    pub fn remove(&mut self, id: u64) {
        if self.divers.remove(&id).is_some() {
            self.rev += 1;
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PresenceMoveDatagram {
    pub diver_id: u64,
    pub presence_token: u64,
    pub seq: u64,
    pub pos: [f32; 3],
    pub yaw_deg: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PresenceBroadcast {
    pub diver_id: u64,
    pub seq: u64,
    pub pos: [f32; 3],
    pub yaw_deg: f32,
}

pub fn valid_pose(pos: [f32; 3], yaw_deg: f32) -> bool {
    pos.iter().all(|v| v.is_finite() && v.abs() <= 20.)
        && pos[1] == 0.
        && yaw_deg.is_finite()
        && yaw_deg.abs() <= 360.
}

impl PresenceRegistry {
    pub fn apply_move(&mut self, pose: PresenceMoveDatagram) -> Option<PresenceBroadcast> {
        if !valid_pose(pose.pos, pose.yaw_deg) {
            return None;
        }
        let diver = self.divers.get_mut(&pose.diver_id)?;
        if diver.token != pose.presence_token || pose.seq <= diver.snapshot.seq {
            return None;
        }
        diver.snapshot.seq = pose.seq;
        diver.snapshot.pos = pose.pos;
        diver.snapshot.yaw_deg = pose.yaw_deg;
        Some(PresenceBroadcast {
            diver_id: pose.diver_id,
            seq: pose.seq,
            pos: pose.pos,
            yaw_deg: pose.yaw_deg,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EvaluatedDiver {
    pub diver_id: u64,
    pub display_name: String,
    pub identity_kind: String,
    pub pos: [f64; 3],
    pub yaw_deg: f64,
    pub color: String,
    pub is_self: bool,
}

struct InterpolatedDiver {
    snapshot: DiverSnapshot,
    current_pos: [f64; 3],
    current_yaw: f64,
}

pub(crate) struct ViewerPresence {
    self_id: u64,
    rev: u64,
    divers: std::collections::BTreeMap<u64, InterpolatedDiver>,
    last_evaluation: std::time::Instant,
}

impl ViewerPresence {
    pub fn new(self_id: u64, roster: PresenceRoster) -> Self {
        let mut state = Self {
            self_id,
            rev: 0,
            divers: Default::default(),
            last_evaluation: std::time::Instant::now(),
        };
        state.reconcile(roster);
        state
    }

    pub fn reconcile(&mut self, roster: PresenceRoster) {
        if roster.rev <= self.rev {
            return;
        }
        self.rev = roster.rev;
        self.divers
            .retain(|id, _| roster.divers.iter().any(|s| s.diver_id == *id));
        for snapshot in roster.divers {
            if let Some(diver) = self.divers.get_mut(&snapshot.diver_id) {
                if snapshot.seq > diver.snapshot.seq {
                    diver.snapshot = snapshot;
                }
            } else {
                self.divers.insert(
                    snapshot.diver_id,
                    InterpolatedDiver {
                        current_pos: snapshot.pos.map(f64::from),
                        current_yaw: snapshot.yaw_deg as f64,
                        snapshot,
                    },
                );
            }
        }
    }

    pub fn receive(&mut self, pose: PresenceBroadcast) {
        if !valid_pose(pose.pos, pose.yaw_deg) {
            return;
        }
        if let Some(diver) = self.divers.get_mut(&pose.diver_id)
            && pose.seq > diver.snapshot.seq
        {
            diver.snapshot.seq = pose.seq;
            diver.snapshot.pos = pose.pos;
            diver.snapshot.yaw_deg = pose.yaw_deg;
        }
    }

    pub fn evaluate(&mut self) -> Vec<EvaluatedDiver> {
        let now = std::time::Instant::now();
        let dt = now.duration_since(self.last_evaluation).as_secs_f64();
        self.last_evaluation = now;
        self.evaluate_step(dt)
    }

    fn evaluate_step(&mut self, dt: f64) -> Vec<EvaluatedDiver> {
        let alpha = 1. - (-dt.max(0.) * 14.).exp();
        self.divers
            .values_mut()
            .map(|d| {
                for (current, target) in d.current_pos.iter_mut().zip(d.snapshot.pos) {
                    *current += (f64::from(target) - *current) * alpha;
                }
                let delta =
                    (f64::from(d.snapshot.yaw_deg) - d.current_yaw + 180.).rem_euclid(360.) - 180.;
                d.current_yaw = (d.current_yaw + delta * alpha + 180.).rem_euclid(360.) - 180.;
                let (display_name, identity_kind) = match &d.snapshot.identity {
                    DiverIdentity::Guest { display_name } => (display_name.clone(), "guest"),
                    DiverIdentity::CreoId { handle, .. } => {
                        let formatted = if handle.starts_with('@') {
                            handle.clone()
                        } else {
                            format!("@{handle}")
                        };
                        (formatted, "creo_id")
                    }
                };
                EvaluatedDiver {
                    diver_id: d.snapshot.diver_id,
                    display_name,
                    identity_kind: identity_kind.into(),
                    pos: d.current_pos,
                    yaw_deg: d.current_yaw,
                    color: d.snapshot.color.clone(),
                    is_self: self.self_id == d.snapshot.diver_id,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolation_takes_short_yaw_arc_and_stale_rosters_never_rewind_or_resurrect() {
        let mut registry = PresenceRegistry::default();
        let (id, _) = registry.join(Some("mako".into())).unwrap();
        let snapshot = &mut registry.divers.get_mut(&id).unwrap().snapshot;
        snapshot.pos = [0., 0., 3.];
        snapshot.yaw_deg = 170.;
        let mut viewer = ViewerPresence::new(id, registry.roster());
        viewer.receive(PresenceBroadcast {
            diver_id: id,
            seq: 2,
            pos: [2., 0., 3.],
            yaw_deg: -170.,
        });
        viewer.receive(PresenceBroadcast {
            diver_id: id,
            seq: 1,
            pos: [9., 0., 3.],
            yaw_deg: 0.,
        });
        let frame = viewer.evaluate_step(2_f64.ln() / 14.);
        assert!((frame[0].pos[0] - 1.).abs() < 1e-10, "halfway position");
        assert!(
            (frame[0].yaw_deg.abs() - 180.).abs() < 1e-10,
            "short arc crosses 180, not 0"
        );
        assert!(frame[0].is_self);
        registry.rev += 1;
        viewer.reconcile(registry.roster()); // stale pose, newer membership revision
        let frame = viewer.evaluate_step(1.);
        assert!((frame[0].pos[0] - 2.).abs() < 1e-5);
        let stale_roster = registry.roster();
        registry.remove(id);
        viewer.reconcile(registry.roster());
        viewer.reconcile(stale_roster);
        viewer.receive(PresenceBroadcast {
            diver_id: id,
            seq: 3,
            pos: [2., 0., 3.],
            yaw_deg: 0.,
        });
        assert!(viewer.evaluate_step(1.).is_empty());
    }

    #[test]
    fn all_nonfinite_components_and_nonfloor_poses_are_rejected() {
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 21.] {
            for axis in 0..3 {
                let mut pos = [0., 0., 3.];
                pos[axis] = value;
                assert!(!valid_pose(pos, 0.));
            }
        }
        for yaw in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 361.] {
            assert!(!valid_pose([0., 0., 3.], yaw));
        }
        assert!(!valid_pose([0., 0.1, 3.], 0.));
        assert!(valid_pose([-20., 0., 20.], -180.));
    }

    #[test]
    fn identity_preserves_creo_extension_and_join_only_accepts_display_name() {
        let identity = DiverIdentity::CreoId {
            user_id: "user-id".into(),
            handle: "mako".into(),
        };
        let value = serde_json::to_value(&identity).unwrap();
        assert_eq!(value["kind"], "creo_id");
        assert_eq!(
            serde_json::from_value::<DiverIdentity>(value).unwrap(),
            identity
        );
        let req: JoinRequest = serde_json::from_value(
            serde_json::json!({"identity":{"kind":"creo_id","user_id":"forged","handle":"admin"}}),
        )
        .unwrap();
        let mut registry = PresenceRegistry::default();
        let (id, _) = registry.join(req.display_name).unwrap();
        assert!(matches!(
            registry.divers[&id].snapshot.identity,
            DiverIdentity::Guest { .. }
        ));
    }
}
