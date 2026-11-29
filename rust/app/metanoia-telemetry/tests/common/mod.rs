#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(dead_code)]

use metanoia_telemetry::{Config, ManualClock, Telemetry, Versions};
use std::path::Path;
use std::sync::Mutex;

/// The panic hook is process-global. Tests that install or restore it hold this lock.
pub static HOOK_LOCK: Mutex<()> = Mutex::new(());

pub fn versions() -> Versions {
    Versions {
        app: "1.2.3".into(),
        core: "0.1.0".into(),
        engine: "0.2.0".into(),
        content: "c1".into(),
        models: "m1".into(),
        platform: "test".into(),
    }
}

pub fn telemetry_in(dir: &Path, clock: &ManualClock) -> Telemetry {
    let mut config = Config::new(dir, versions());
    config.clock = Box::new(clock.clone());
    Telemetry::init(config).unwrap()
}
