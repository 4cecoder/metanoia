//! Brand art: the Metanoia icon (white Greek delta with a crossbar on a blue rounded tile).
//! One SVG master (`assets/brand/emblem.svg`, a vector redraw of the original icon) feeds the window icon, the rail
//! mark, empty states and the packaged app icons (`mh icon`).

use egui::{Image, ImageSource, Vec2};

/// The emblem SVG source.
pub const EMBLEM_SVG: &[u8] = include_bytes!("../assets/brand/emblem.svg");

/// Rasterises the emblem to straight (non-premultiplied) RGBA, `size` pixels square.
/// Returns `None` only if the bundled SVG fails to parse, which a test rules out.
pub fn emblem_rgba(size: u32) -> Option<Vec<u8>> {
    let tree = resvg::usvg::Tree::from_data(EMBLEM_SVG, &resvg::usvg::Options::default()).ok()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size)?;
    let scale = size as f32 / tree.size().width();
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Some(
        pixmap
            .pixels()
            .iter()
            .flat_map(|p| {
                let c = p.demultiply();
                [c.red(), c.green(), c.blue(), c.alpha()]
            })
            .collect(),
    )
}

/// The emblem as an egui image, `size` points square.
pub fn emblem_image(size: f32) -> Image<'static> {
    Image::new(ImageSource::Bytes {
        uri: "bytes://metanoia/brand/emblem.svg".into(),
        bytes: EMBLEM_SVG.into(),
    })
    .fit_to_exact_size(Vec2::splat(size))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn emblem_rasterises_opaque_center_and_transparent_corner() {
        let size = 128;
        let rgba = emblem_rgba(size).expect("emblem parses");
        assert_eq!(rgba.len(), (size * size * 4) as usize);
        let px = |x: u32, y: u32| &rgba[((y * size + x) * 4) as usize..][..4];
        assert_eq!(
            px(0, 0)[3],
            0,
            "corner outside the rounded tile is transparent"
        );
        assert_eq!(px(size / 2, size / 2)[3], 255, "tile centre is opaque");
    }
}
