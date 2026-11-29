//! Lucide line icons (ISC licence, `assets/icons/LICENSE`), vendored as SVG and rasterised by
//! `egui_extras`' svg loader. The SVG strokes are white, so `tint` gives the token colour.

use egui::{Color32, Image, ImageSource, Vec2};

/// One icon in the app's set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    BookOpen,
    Search,
    GraduationCap,
    Library,
    NotebookPen,
    Bookmark,
    Mic,
    ChartColumn,
    Settings,
    Play,
    Pause,
    Square,
    ChevronLeft,
    ChevronRight,
    PanelRight,
    Highlighter,
    Copy,
    StickyNote,
}

impl Icon {
    /// The vendored SVG source.
    pub fn svg(self) -> &'static [u8] {
        match self {
            Icon::BookOpen => include_bytes!("../assets/icons/book-open.svg"),
            Icon::Search => include_bytes!("../assets/icons/search.svg"),
            Icon::GraduationCap => include_bytes!("../assets/icons/graduation-cap.svg"),
            Icon::Library => include_bytes!("../assets/icons/library.svg"),
            Icon::NotebookPen => include_bytes!("../assets/icons/notebook-pen.svg"),
            Icon::Bookmark => include_bytes!("../assets/icons/bookmark.svg"),
            Icon::Mic => include_bytes!("../assets/icons/mic.svg"),
            Icon::ChartColumn => include_bytes!("../assets/icons/chart-column.svg"),
            Icon::Settings => include_bytes!("../assets/icons/settings.svg"),
            Icon::Play => include_bytes!("../assets/icons/play.svg"),
            Icon::Pause => include_bytes!("../assets/icons/pause.svg"),
            Icon::Square => include_bytes!("../assets/icons/square.svg"),
            Icon::ChevronLeft => include_bytes!("../assets/icons/chevron-left.svg"),
            Icon::ChevronRight => include_bytes!("../assets/icons/chevron-right.svg"),
            Icon::PanelRight => include_bytes!("../assets/icons/panel-right.svg"),
            Icon::Highlighter => include_bytes!("../assets/icons/highlighter.svg"),
            Icon::Copy => include_bytes!("../assets/icons/copy.svg"),
            Icon::StickyNote => include_bytes!("../assets/icons/sticky-note.svg"),
        }
    }

    /// Stable loader URI, unique per icon.
    pub fn uri(self) -> String {
        format!("bytes://metanoia/icons/{self:?}.svg").to_lowercase()
    }

    /// The icon as an egui image, `size` points square, tinted to `color`.
    pub fn image(self, size: f32, color: Color32) -> Image<'static> {
        Image::new(ImageSource::Bytes {
            uri: self.uri().into(),
            bytes: self.svg().into(),
        })
        .fit_to_exact_size(Vec2::splat(size))
        .tint(color)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_a_vendored_svg_with_a_unique_uri() {
        let all = [
            Icon::BookOpen,
            Icon::Search,
            Icon::GraduationCap,
            Icon::Library,
            Icon::NotebookPen,
            Icon::Bookmark,
            Icon::Mic,
            Icon::ChartColumn,
            Icon::Settings,
            Icon::Play,
            Icon::Pause,
            Icon::Square,
            Icon::ChevronLeft,
            Icon::ChevronRight,
            Icon::PanelRight,
            Icon::Highlighter,
            Icon::Copy,
            Icon::StickyNote,
        ];
        let mut uris: Vec<String> = all.iter().map(|i| i.uri()).collect();
        for icon in all {
            let svg = std::str::from_utf8(icon.svg()).expect("utf8 svg");
            assert!(svg.contains("<svg"), "{icon:?} is not an svg");
            assert!(
                svg.contains("#ffffff"),
                "{icon:?} must be white for tinting"
            );
        }
        uris.sort();
        uris.dedup();
        assert_eq!(uris.len(), 18);
    }
}
