//! metanoia-insights: on-device, gamified reading analytics.
//!
//! Pure over an event stream and an injected timezone. Nothing reads the wall clock.
//! `insights.db` is derived and rebuildable from the telemetry journal, so it is never
//! authoritative. Pipeline: telemetry record -> [`activity::from_telemetry`] -> [`session`]
//! sessionizer -> [`fold`] -> [`store::InsightsDb`] -> [`summary::InsightsSummary`] JSON.

pub mod achievements;
pub mod activity;
pub mod error;
pub mod fold;
pub mod session;
pub mod store;
pub mod streak;
pub mod summary;
pub mod time;

pub use achievements::{AchievementSpec, Rule, ACHIEVEMENTS};
pub use activity::{
    from_telemetry, ActivityEvent, ActivityKind, ChapterRef, Layer, Location, StudyKind,
};
pub use error::InsightsError;
pub use fold::{fold_all, Derived, Fold};
pub use store::InsightsDb;
pub use summary::{Goals, InsightsSummary, Ring, RingKind, WeeklyRecap};
pub use time::{FixedOffset, OffsetSchedule, Timezone};
