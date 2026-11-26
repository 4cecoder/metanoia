//! Adapts `metanoia-glass` to the UI crate's `GlassSink`, so `metanoia-ui` does not depend on the GPU crate.

use metanoia_glass::Glass;
use metanoia_ui::GlassSink;

#[derive(Debug)]
/// Registers panels with the glass background when it exists; otherwise the UI paints frosted fills.
pub struct GlassPanels<'a> {
    pub glass: Option<&'a mut Glass>,
}

impl GlassSink for GlassPanels<'_> {
    fn register_panel(&mut self, rect: egui::Rect, radius: f32) -> bool {
        self.register_panel_depth(rect, radius, 1)
    }

    fn register_panel_depth(&mut self, rect: egui::Rect, radius: f32, level: u8) -> bool {
        match self.glass.as_deref_mut() {
            Some(glass) => {
                glass.panel_depth(rect, radius, 1.0, level);
                true
            }
            None => false,
        }
    }
}
