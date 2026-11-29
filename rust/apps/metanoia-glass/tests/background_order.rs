#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! The glass callback must sit under the widgets on the shared background layer. Shapes
//! paint in insertion order, so a callback added after the UI covers every widget (the
//! "glass panels without widgets" screenshots).

use egui::{Color32, LayerId, Shape};
use metanoia_glass::{fill_background_slot, reserve_background_slot};

fn marker(color: Color32) -> Shape {
    Shape::rect_filled(
        egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(10.0, 10.0)),
        0.0,
        color,
    )
}

fn fills(out: &egui::FullOutput) -> Vec<Color32> {
    out.shapes
        .iter()
        .filter_map(|c| match &c.shape {
            Shape::Rect(r) => Some(r.fill),
            _ => None,
        })
        .collect()
}

#[test]
fn background_filled_after_the_ui_still_paints_first() {
    let ctx = egui::Context::default();
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        let ctx = ui.ctx().clone();
        let slot = reserve_background_slot(&ctx);
        // The UI draws its widgets on the background layer.
        ctx.layer_painter(LayerId::background())
            .add(marker(Color32::RED));
        // Filled last, like `Glass::paint_background`.
        fill_background_slot(&ctx, slot, marker(Color32::BLUE));
    });
    out.textures_delta.clear();
    assert_eq!(fills(&out), vec![Color32::BLUE, Color32::RED]);
}

#[test]
fn adding_after_the_ui_without_a_slot_would_cover_it() {
    // Documents the failure the slot prevents.
    let ctx = egui::Context::default();
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        let ctx = ui.ctx().clone();
        let painter = ctx.layer_painter(LayerId::background());
        painter.add(marker(Color32::RED));
        painter.add(marker(Color32::BLUE));
    });
    out.textures_delta.clear();
    assert_eq!(fills(&out), vec![Color32::RED, Color32::BLUE]);
}
