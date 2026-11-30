//! 時刻付き空間状態（`TimedSlotValue`）と `TimedStateBuffer`。
//! 途中入場（Late Join）時の最新スナップショット合流と、`at_time_us <= playhead_time_us` での同期反映。
//! Memory: `mem_1ChYqoEqzifLSKCqyQU1UG`

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::timeline::{Beats, TimeUs};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TimedSlotValue {
    pub rev: u64,
    pub at_time_us: TimeUs,
    pub at_beats: Beats,
    pub value: serde_json::Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TimedSlotUpdate {
    pub slot: String,
    pub entry: TimedSlotValue,
}

#[derive(Default)]
pub struct TimedStateBuffer {
    active: BTreeMap<String, TimedSlotValue>,
    pending: Vec<TimedSlotUpdate>,
}

impl TimedStateBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    /// 途中入場（Late Join）時に受け取った最新スナップショットを合流させる。
    /// 同じ slot で手元の `rev` より新しいものだけを反映する。
    pub fn apply_snapshot(&mut self, snapshot: BTreeMap<String, TimedSlotValue>) {
        for (slot, entry) in snapshot {
            let should_apply = match self.active.get(&slot) {
                Some(current) => entry.rev > current.rev,
                None => true,
            };
            if should_apply {
                self.active.insert(slot, entry);
            }
        }
    }

    /// 時刻付きの状態変動を予約キューに追加する。
    pub fn schedule_update(&mut self, update: TimedSlotUpdate) {
        self.pending.push(update);
        self.pending
            .sort_by_key(|u| (u.entry.at_time_us, u.entry.rev));
    }

    /// CoreAudio 出力時刻から定まった `playhead_time_us` 以下の状態変動をすべて確定状態へ昇格させる。
    pub fn advance_to(&mut self, playhead_time_us: TimeUs) -> &BTreeMap<String, TimedSlotValue> {
        let mut remaining = Vec::with_capacity(self.pending.len());
        for update in self.pending.drain(..) {
            if update.entry.at_time_us <= playhead_time_us {
                let should_apply = match self.active.get(&update.slot) {
                    Some(current) => update.entry.rev > current.rev,
                    None => true,
                };
                if should_apply {
                    self.active.insert(update.slot, update.entry);
                }
            } else {
                remaining.push(update);
            }
        }
        self.pending = remaining;
        &self.active
    }

    pub fn current_state(&self) -> &BTreeMap<String, TimedSlotValue> {
        &self.active
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn timed_state_applies_only_when_playhead_reaches_target_time() {
        let mut buf = TimedStateBuffer::new();
        let mut initial = BTreeMap::new();
        initial.insert(
            "light".to_string(),
            TimedSlotValue {
                rev: 1,
                at_time_us: TimeUs(0),
                at_beats: Beats(0),
                value: json!("dim"),
            },
        );
        buf.apply_snapshot(initial);

        // Schedule a future beat drop light flash at t = 1_000_000 us
        buf.schedule_update(TimedSlotUpdate {
            slot: "light".to_string(),
            entry: TimedSlotValue {
                rev: 2,
                at_time_us: TimeUs(1_000_000),
                at_beats: Beats(2_000_000),
                value: json!("burst-strobe"),
            },
        });

        // At playhead = 999_999 us, light must still be "dim"
        let state_before = buf.advance_to(TimeUs(999_999));
        assert_eq!(state_before.get("light").unwrap().value, json!("dim"));

        // At playhead = 1_000_000 us (exact audio output instant), light switches to "burst-strobe"
        let state_at = buf.advance_to(TimeUs(1_000_000));
        assert_eq!(state_at.get("light").unwrap().value, json!("burst-strobe"));
        assert_eq!(state_at.get("light").unwrap().rev, 2);
    }
}
