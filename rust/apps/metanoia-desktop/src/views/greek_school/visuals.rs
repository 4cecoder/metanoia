//! Compact visual mnemonics. These appear beside an explanation or a revealed
//! answer, never on the recall side of a card.
use egui::{epaint::CubicBezierShape, Color32, Rect, Role, Sense, Shape, Stroke, Ui};
use metanoia_ui::current_palette;

use super::set_label;

pub(super) const ANIMALS: [&str; 5] = ["G286", "G4058", "G3023", "G2486", "G4263"];

#[derive(Clone, Copy)]
enum Picture {
    Lamb,
    Dove,
    Lion,
    Fish,
    Sheep,
    Word,
    Light,
    Dawn,
    Love,
    Eye,
    Tent,
    Gift,
    House,
    Mountain,
    Waves,
    Sky,
    Search,
    Garment,
    Tree,
    Runner,
    Gate,
    Triangle,
    Ladder,
    Columns,
    Table,
    Thread,
    Trident,
    Zigzag,
}

fn cue(key: &str) -> Option<(Picture, &'static str)> {
    use Picture::*;
    Some(match key {
        "G286" | "G721" => (Lamb, "Lamb"),
        "G4058" => (Dove, "Dove or pigeon"),
        "G3023" => (Lion, "Lion"),
        "G2486" => (Fish, "Fish"),
        "G4263" => (Sheep, "Sheep"),
        "G3056" | "G3004" | "G2036" | "λόγος" | "λέγω" => (Word, "Spoken words"),
        "G5457" | "G5458" | "φῶς" => (Light, "Light"),
        "G746" | "G2250" | "ἀρχῇ" | "ἡμέρα" => (Dawn, "The start of a day"),
        "G25" | "G26" | "G2588" | "ἀγαπᾷ" => (Love, "Heart"),
        "G3788" | "G3708" | "G872" | "G1689" | "ἀφορῶντες" => (Eye, "Looking closely"),
        "G4633" | "G4637" => (Tent, "Tent"),
        "G1325" | "G1435" | "G2983" | "ἐλάβομεν" | "ἔλαβον" | "δοθήσεται" => {
            (Gift, "Giving and receiving")
        }
        "G3624" | "G2730" => (House, "House"),
        "G3735" => (Mountain, "Mountain"),
        "G5204" | "G2281" | "G4215" => (Waves, "Water"),
        "G3772" | "οὐρανὸν" => (Sky, "Sky"),
        "G2212" => (Search, "Searching"),
        "G1742" | "G2440" | "ἐνδύματος" => (Garment, "Clothing"),
        "G1186" | "G1636" => (Tree, "Tree"),
        "G5143" | "τρέχωμεν" => (Runner, "Running"),
        "A3" => (Gate, "Gamma · gate"),
        "A4" => (Triangle, "Delta · triangle"),
        "A6" => (Zigzag, "Zeta · zigzag"),
        "A8" => (Thread, "Theta · thread"),
        "A11" => (Ladder, "Lambda · ladder"),
        "A16" => (Columns, "Pi · porch"),
        "A19" => (Table, "Tau · table"),
        "A23" => (Trident, "Psi · trident"),
        _ => return None,
    })
}

pub(super) fn beside(ui: &mut Ui, key: &str, content: impl FnOnce(&mut Ui)) {
    let Some((picture, caption)) = cue(key) else {
        content(ui);
        return;
    };
    let illustrate = |ui: &mut Ui| {
        let size = ui.available_width().min(94.0);
        let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(size), Sense::hover());
        set_label(&response, Role::Image, caption);
        response.on_hover_text(caption);
        if ui.is_rect_visible(rect) {
            draw(ui, rect, picture);
        }
    };
    if ui.available_width() < 285.0 {
        illustrate(ui);
        content(ui);
    } else {
        ui.horizontal_top(|ui| {
            illustrate(ui);
            ui.add_space(6.0);
            ui.vertical(content);
        });
    }
}

// Coordinates are percentages of the rounded tile. The same geometry works
// with the app's day and night palettes and at any display scale.
fn draw(ui: &Ui, rect: Rect, picture: Picture) {
    use Picture::*;
    let p = current_palette(ui.ctx());
    let paint = ui.painter();
    let s = rect.width() / 100.0;
    let point = |[x, y]: [u8; 2]| rect.min + egui::vec2(f32::from(x), f32::from(y)) * s;
    let ink = p.fg_scripture;
    let bg = p.bg_base;
    let teal = p.accent_teal;
    let gold = p.gold;
    let stroke = |color| Stroke::new(2.6 * s, color);
    let path = |color, pts: &[[u8; 2]]| {
        paint.add(Shape::line(
            pts.iter().copied().map(point).collect(),
            stroke(color),
        ));
    };
    let curve = |color, pts: [[u8; 2]; 4]| {
        paint.add(CubicBezierShape::from_points_stroke(
            pts.map(point),
            false,
            Color32::TRANSPARENT,
            stroke(color),
        ));
    };
    let dot = |color, center, radius: u8| {
        paint.circle_filled(point(center), f32::from(radius) * s, color);
    };
    let ring = |color, center, radius: u8| {
        paint.circle_stroke(point(center), f32::from(radius) * s, stroke(color));
    };
    paint.rect_filled(rect, 16, bg);
    paint.circle_filled(rect.center(), 42.0 * s, p.selection);
    match picture {
        Lion | Lamb => {
            if matches!(picture, Lion) {
                for i in 0..12 {
                    let angle = i as f32 * std::f32::consts::TAU / 12.0;
                    paint.circle_filled(
                        rect.center() + egui::vec2(angle.cos(), angle.sin()) * 26.0 * s,
                        11.5 * s,
                        gold,
                    );
                }
                for x in [30, 70] {
                    dot(bg, [x, 31], 9);
                    dot(gold, [x, 31], 5);
                }
            } else {
                curve(ink, [[34, 36], [11, 24], [11, 62], [33, 47]]);
                curve(ink, [[66, 36], [89, 24], [89, 62], [67, 47]]);
            }
            dot(ink, [50, 51], 26);
            dot(bg, [50, 51], 23);
            if matches!(picture, Lamb) {
                for (x, y) in [(33, 33), (41, 27), (50, 25), (59, 27), (67, 33)] {
                    dot(ink, [x, y], 8);
                }
            }
            for x in [39, 61] {
                dot(teal, [x, 48], 3);
            }
            path(gold, &[[45, 55], [55, 55], [50, 60], [45, 55]]);
            curve(ink, [[40, 63], [42, 67], [47, 67], [50, 60]]);
            curve(ink, [[60, 63], [58, 67], [53, 67], [50, 60]]);
        }
        Sheep => {
            for x in [32, 56] {
                path(gold, &[[x, 64], [x, 80], [x + 5, 80]]);
            }
            for (x, y) in [
                (27, 46),
                (35, 36),
                (48, 35),
                (57, 44),
                (54, 56),
                (40, 58),
                (29, 55),
            ] {
                dot(ink, [x, y], 13);
            }
            curve(teal, [[38, 50], [31, 42], [43, 36], [46, 45]]);
            dot(teal, [69, 47], 15);
            dot(bg, [74, 45], 2);
            curve(bg, [[61, 40], [48, 29], [47, 49], [61, 47]]);
            path(teal, &[[15, 81], [22, 81], [20, 74]]);
        }
        Dove => {
            curve(ink, [[15, 74], [49, 63], [40, 36], [65, 33]]);
            curve(ink, [[65, 33], [79, 29], [80, 48], [73, 56]]);
            curve(ink, [[73, 56], [68, 69], [50, 74], [37, 75]]);
            path(ink, &[[37, 75], [17, 84], [24, 76], [15, 74]]);
            curve(teal, [[55, 49], [37, 47], [26, 37], [20, 20]]);
            curve(teal, [[20, 20], [51, 25], [58, 28], [62, 48]]);
            curve(teal, [[26, 43], [33, 51], [42, 55], [51, 55]]);
            dot(gold, [70, 41], 2);
            path(gold, &[[78, 42], [88, 47], [78, 48]]);
        }
        Fish => {
            curve(teal, [[14, 50], [31, 20], [55, 28], [71, 50]]);
            curve(teal, [[14, 50], [31, 80], [55, 72], [71, 50]]);
            path(gold, &[[71, 50], [86, 33], [82, 50], [86, 67], [71, 50]]);
            curve(ink, [[35, 38], [44, 44], [44, 56], [35, 62]]);
            dot(ink, [28, 48], 3);
            path(teal, &[[38, 31], [55, 22], [55, 35]]);
            ring(ink, [19, 27], 3);
            ring(ink, [29, 18], 2);
        }
        Word => {
            path(
                ink,
                &[
                    [19, 24],
                    [81, 24],
                    [81, 65],
                    [48, 65],
                    [30, 78],
                    [30, 65],
                    [19, 65],
                    [19, 24],
                ],
            );
            path(teal, &[[32, 39], [68, 39]]);
            path(gold, &[[32, 50], [57, 50]]);
        }
        Light | Dawn => {
            if matches!(picture, Light) {
                ring(gold, [50, 50], 15);
                for i in 0..12 {
                    let a = i as f32 * std::f32::consts::TAU / 12.0;
                    let dir = egui::vec2(a.cos(), a.sin()) * s;
                    paint.line_segment(
                        [rect.center() + dir * 23.0, rect.center() + dir * 33.0],
                        stroke(gold),
                    );
                }
            } else {
                curve(gold, [[30, 58], [30, 31], [70, 31], [70, 58]]);
                for (x, y) in [(20, 32), (50, 19), (80, 32)] {
                    path(gold, &[[x, y], [(x + 50) / 2, (y + 52) / 2]]);
                }
                path(teal, &[[14, 58], [86, 58]]);
                path(teal, &[[25, 68], [75, 68]]);
                path(teal, &[[38, 77], [62, 77]]);
            }
        }
        Love => {
            curve(gold, [[50, 77], [0, 41], [29, 15], [50, 37]]);
            curve(gold, [[50, 77], [100, 41], [71, 15], [50, 37]]);
        }
        Eye => {
            curve(ink, [[13, 50], [35, 19], [65, 19], [87, 50]]);
            curve(ink, [[13, 50], [35, 81], [65, 81], [87, 50]]);
            ring(teal, [50, 50], 13);
            dot(gold, [50, 50], 5);
        }
        Tent | Triangle => {
            path(ink, &[[16, 74], [50, 20], [84, 74], [16, 74]]);
            if matches!(picture, Tent) {
                path(teal, &[[38, 74], [50, 49], [62, 74]]);
            } else {
                path(teal, &[[44, 40], [54, 53], [42, 61], [48, 74]]);
            }
        }
        Gift => {
            path(teal, &[[23, 46], [23, 76], [77, 76], [77, 46]]);
            path(ink, &[[18, 34], [82, 34], [82, 46], [18, 46], [18, 34]]);
            path(gold, &[[50, 76], [50, 34]]);
            curve(gold, [[50, 34], [16, 33], [42, 7], [50, 34]]);
            curve(gold, [[50, 34], [84, 33], [58, 7], [50, 34]]);
        }
        House => {
            path(gold, &[[15, 46], [50, 19], [85, 46]]);
            path(ink, &[[25, 39], [25, 77], [75, 77], [75, 39]]);
            path(teal, &[[43, 77], [43, 56], [57, 56], [57, 77]]);
        }
        Mountain => {
            path(ink, &[[12, 73], [43, 24], [73, 73], [12, 73]]);
            path(teal, &[[33, 41], [41, 45], [46, 39], [54, 42]]);
            path(ink, &[[56, 44], [65, 34], [88, 73], [73, 73]]);
        }
        Waves => {
            for y in [35, 50, 65] {
                curve(teal, [[16, y], [27, y - 18], [39, y + 18], [50, y]]);
                curve(teal, [[50, y], [61, y - 18], [73, y + 18], [84, y]]);
            }
        }
        Sky => {
            curve(gold, [[53, 22], [15, 28], [24, 88], [73, 66]]);
            curve(gold, [[53, 22], [32, 45], [55, 73], [73, 66]]);
            path(ink, &[[67, 24], [67, 44]]);
            path(ink, &[[57, 34], [77, 34]]);
        }
        Search => {
            ring(ink, [43, 43], 22);
            path(gold, &[[59, 59], [78, 78]]);
        }
        Garment => {
            path(
                teal,
                &[
                    [37, 25],
                    [16, 39],
                    [25, 51],
                    [34, 46],
                    [32, 76],
                    [68, 76],
                    [66, 46],
                    [75, 51],
                    [84, 39],
                    [63, 25],
                ],
            );
            curve(gold, [[37, 25], [42, 38], [58, 38], [63, 25]]);
        }
        Tree => {
            for (x, y) in [(34, 44), (50, 30), (66, 44), (50, 47)] {
                dot(teal, [x, y], 16);
            }
            path(ink, &[[50, 78], [50, 34]]);
            path(ink, &[[38, 44], [50, 55], [63, 42]]);
        }
        Runner => {
            dot(gold, [62, 22], 7);
            path(
                teal,
                &[[27, 45], [40, 32], [56, 36], [43, 55], [62, 61], [55, 80]],
            );
            path(ink, &[[56, 36], [68, 49], [81, 40]]);
            path(ink, &[[43, 55], [31, 69], [14, 63]]);
        }
        Gate => {
            path(ink, &[[27, 78], [27, 23], [73, 23]]);
            path(teal, &[[36, 75], [62, 67], [62, 33], [36, 32], [36, 75]]);
            dot(gold, [55, 51], 2);
        }
        Ladder => {
            for y in [42, 54, 66] {
                path(gold, &[[50 - (y - 18) / 2, y], [50 + (y - 18) / 2, y]]);
            }
            path(ink, &[[20, 78], [50, 18], [80, 78]]);
        }
        Columns | Table => {
            path(gold, &[[17, 27], [83, 27]]);
            if matches!(picture, Columns) {
                for x in [28, 72] {
                    path(ink, &[[x, 27], [x, 73]]);
                }
            } else {
                path(ink, &[[50, 27], [50, 73]]);
            }
            path(teal, &[[20, 73], [80, 73]]);
        }
        Thread => {
            ring(ink, [50, 50], 28);
            path(gold, &[[14, 50], [86, 50]]);
        }
        Trident => {
            path(ink, &[[50, 18], [50, 82]]);
            curve(teal, [[24, 24], [22, 73], [78, 73], [76, 24]]);
            for x in [24, 76] {
                path(gold, &[[x - 5, 30], [x, 21], [x + 5, 30]]);
            }
        }
        Zigzag => {
            path(ink, &[[25, 25], [75, 25], [25, 75], [75, 75]]);
            dot(gold, [25, 25], 4);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn labelled_animal_drawings() {
        use egui_kittest::kittest::Queryable;
        let h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(555.0, 142.0))
            .with_context_setup(|ctx| metanoia_ui::Theme::apply(ctx, metanoia_ui::Mode::Night, 1.0))
            .build_ui(|ui| {
                ui.horizontal_top(|ui| {
                    for id in ANIMALS {
                        ui.vertical(|ui| {
                            ui.set_width(96.0);
                            beside(ui, id, |ui| {
                                ui.small(id);
                            });
                        });
                    }
                });
            });
        for label in ["Lamb", "Dove or pigeon", "Lion", "Fish", "Sheep"] {
            h.get_by_role_and_label(Role::Image, label);
        }
    }
}
