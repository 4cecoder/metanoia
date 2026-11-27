#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! The QA `responsive` finding: a long burst of chapter navigation with odd settings and
//! resizes stopped the app answering. The UI thread must keep up (every frame returns), so
//! the burst runs on a watchdog thread that fails the test instead of hanging it.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use metanoia_desktop::catalog::Catalog;
use metanoia_desktop::DesktopApp;
use metanoia_runtime::{Paths, Runtime};
use metanoia_state::{Action, Passage, SettingsPatch};

const WATCHDOG: Duration = Duration::from_secs(90);

fn build_app(data_dir: &std::path::Path) -> DesktopApp {
    let content = data_dir.join("content");
    metanoia_db::corpus::fixture::write_fixture(&content).unwrap();
    let paths = Paths {
        content_dir: content.clone(),
        content_db: None,
        user_db: data_dir.join("user.db"),
        settings_json: data_dir.join("settings.json"),
    };
    let runtime = Runtime::new(paths).expect("runtime opens");
    let catalog = Catalog::load(&content, "orthodox").expect("catalog loads");
    DesktopApp::new(runtime, catalog, &egui::Context::default())
}

fn with_watchdog(body: impl FnOnce() -> Duration + Send + 'static) -> Duration {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        tx.send(body()).ok();
    });
    rx.recv_timeout(WATCHDOG)
        .expect("the UI stopped answering: a frame did not return within the watchdog")
}

#[test]
fn chapter_burst_with_bad_settings_and_resizes_keeps_every_frame_short() {
    let worst = with_watchdog(|| {
        let dir = tempfile::tempdir().unwrap();
        let mut h = Harness::builder()
            .with_size(egui::vec2(1280.0, 800.0))
            .build_ui_state(
                |ui, app: &mut DesktopApp| {
                    app.logic();
                    app.show(ui);
                },
                build_app(dir.path()),
            );
        let mut worst = Duration::ZERO;
        let mut frame = |h: &mut Harness<'_, DesktopApp>| {
            let t = Instant::now();
            h.state_mut().wait_idle(Duration::from_millis(20));
            h.run_steps(1);
            worst = worst.max(t.elapsed());
        };
        let set = |h: &mut Harness<'_, DesktopApp>, patch: SettingsPatch| {
            h.state_mut().dispatch(Action::UpdateSettings { patch });
        };
        set(
            &mut h,
            SettingsPatch {
                primary_witness: Some("nope".into()),
                show_apocrypha: Some(true),
                parallel: Some(true),
                parallel_witness: Some("grc-rp2018".into()),
                ..SettingsPatch::default()
            },
        );
        h.state_mut().dispatch(Action::Navigate {
            passage: Passage::new("greek-bible", "John", 4, None),
        });
        for i in 0..60 {
            h.state_mut().dispatch(Action::PrevChapter);
            if i % 7 == 0 {
                h.set_size(egui::vec2(480.0 + (i * 13) as f32, 320.0 + (i * 9) as f32));
            }
            h.state_mut().dispatch(Action::ExtendWindow {
                forward: i % 2 == 0,
            });
            frame(&mut h);
        }
        for _ in 0..20 {
            frame(&mut h);
        }
        worst
    });
    // A frame that takes seconds is a stall, even when it eventually returns.
    assert!(worst < Duration::from_secs(5), "slowest frame {worst:?}");
}
