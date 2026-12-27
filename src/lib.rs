//! floor-burst — 共通 Timeline による 24-bit / 48kHz Audio と Field 状態の同期配信基盤。
//!
//! 仕様: `docs/spec/01-floor-burst.md`
//! 設計: `docs/design/01-timeline-audio-sync.md`
//! アクション: `mem_1ChYqoEqzifLSKCqyQU1UG`

pub mod audio;
pub mod auth;
pub mod club;
pub mod macos_audio;
pub mod queue;
pub mod renderer;
pub mod signals;
pub mod state;
pub mod timeline;
pub mod transport;

pub mod wav;

pub mod presence;

pub mod avatar;
pub mod demo_synth;
pub mod ffi;
