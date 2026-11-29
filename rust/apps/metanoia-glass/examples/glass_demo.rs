//! Standalone demo: `cargo run -p metanoia-glass --example glass_demo`.
//! Three glass panels (left rail, top bar, centre card) over the live fluid background.
//! Move the pointer across the window to stir the fluid.

use eframe::egui;
use metanoia_glass::{Glass, GlassConfig};

struct DemoApp {
    glass: Option<Glass>,
    init_error: Option<String>,
}

impl DemoApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let Some(rs) = cc.wgpu_render_state.as_ref() else {
            return Self {
                glass: None,
                init_error: Some("eframe was not started with the wgpu renderer".into()),
            };
        };
        match Glass::new(rs, GlassConfig::default()) {
            Ok(glass) => Self {
                glass: Some(glass),
                init_error: None,
            },
            Err(e) => Self {
                glass: None,
                init_error: Some(e.to_string()),
            },
        }
    }
}

impl eframe::App for DemoApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let screen = ctx.content_rect();

        if let Some(glass) = self.glass.as_mut() {
            glass.begin_frame(&ctx);
            glass.paint_background(&ctx);
            let rail = egui::Rect::from_min_size(
                screen.min + egui::vec2(16.0, 16.0),
                egui::vec2(200.0, screen.height() - 32.0),
            );
            let bar = egui::Rect::from_min_size(
                screen.min + egui::vec2(232.0, 16.0),
                egui::vec2(screen.width() - 248.0, 56.0),
            );
            let card = egui::Rect::from_center_size(
                screen.center() + egui::vec2(100.0, 40.0),
                egui::vec2(520.0, 360.0),
            );
            glass.panel(rail, 16.0);
            glass.panel(bar, 16.0);
            glass.panel(card, 22.0);
        }

        let fg = egui::Color32::from_rgb(0xc8, 0xd3, 0xf5);
        let accent = egui::Color32::from_rgb(0x7d, 0xcf, 0xff);
        if let Some(e) = &self.init_error {
            ui.colored_label(egui::Color32::from_rgb(0xff, 0x75, 0x7f), e);
        }
        egui::Area::new(ui.scope_id().with("rail"))
            .fixed_pos(screen.min + egui::vec2(36.0, 32.0))
            .show(&ctx, |ui| {
                for tab in [
                    "Reader", "Search", "Study", "Notes", "Library", "Voice", "Stats", "Settings",
                ] {
                    ui.colored_label(fg, tab);
                    ui.add_space(8.0);
                }
            });
        egui::Area::new(ui.scope_id().with("bar"))
            .fixed_pos(screen.min + egui::vec2(252.0, 46.0))
            .show(&ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.colored_label(accent, "Genesis 1:1");
                    ui.colored_label(fg, "   KJV   Search scripture");
                });
            });
        egui::Area::new(ui.scope_id().with("card"))
            .fixed_pos(screen.center() + egui::vec2(-150.0, -150.0))
            .show(&ctx, |ui| {
                ui.colored_label(
                    accent,
                    "In the beginning God created the heaven and the earth.",
                );
                ui.add_space(6.0);
                ui.colored_label(fg, "2  And the earth was without form, and void.");
            });
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        viewport: egui::ViewportBuilder::default()
            .with_title("metanoia-glass demo")
            .with_inner_size([1280.0, 800.0]),
        ..Default::default()
    };
    eframe::run_native(
        "metanoia-glass demo",
        options,
        Box::new(|cc| Ok(Box::new(DemoApp::new(cc)))),
    )
}
