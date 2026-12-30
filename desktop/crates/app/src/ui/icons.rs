//! The icons in shared/icons.json, drawn as lines so that they stay sharp at every size.
use eframe::egui::{epaint::PathStroke, pos2, Color32, Painter, Pos2, Rect, Shape, Stroke};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Deserialize, Default)]
#[serde(default)]
struct Written {
    lines: Vec<String>,
    fills: Vec<String>,
    rings: Vec<[f32; 3]>,
    dots: Vec<[f32; 3]>,
}
struct Icon {
    lines: Vec<(Vec<Pos2>, bool)>,
    fills: Vec<Vec<Pos2>>,
    rings: Vec<[f32; 3]>,
    dots: Vec<[f32; 3]>,
}

/// M, L, C and Z of an SVG path. → the points, and whether it closes
fn points(path: &str) -> (Vec<Pos2>, bool) {
    let mut out: Vec<Pos2> = vec![];
    let mut closed = false;
    let mut at = 0;
    let bytes = path.as_bytes();
    while at < bytes.len() {
        let kind = bytes[at];
        let end = path[at + 1..].find(['M', 'L', 'C', 'Z']).map_or(path.len(), |e| at + 1 + e);
        let v: Vec<f32> = path[at + 1..end].split_whitespace().filter_map(|n| n.parse().ok()).collect();
        let p: Vec<Pos2> = v.chunks_exact(2).map(|c| pos2(c[0], c[1])).collect();
        match kind {
            b'C' if p.len() == 3 => {
                let a = *out.last().unwrap();
                for i in 1..=10 {
                    let t = i as f32 / 10.0;
                    let u = 1.0 - t;
                    let mix = |f: fn(&Pos2) -> f32| u * u * u * f(&a) + 3.0 * u * u * t * f(&p[0]) + 3.0 * u * t * t * f(&p[1]) + t * t * t * f(&p[2]);
                    out.push(pos2(mix(|p| p.x), mix(|p| p.y)));
                }
            }
            b'Z' => closed = true,
            _ => out.extend(p),
        }
        at = end;
    }
    if closed && out.len() > 1 && out[0].distance(*out.last().unwrap()) < 0.01 {
        out.pop();
    }
    (out, closed)
}
fn all() -> &'static HashMap<String, Icon> {
    static ALL: OnceLock<HashMap<String, Icon>> = OnceLock::new();
    ALL.get_or_init(|| {
        #[derive(Deserialize)]
        struct File {
            icons: HashMap<String, Written>,
        }
        let f: File = serde_json::from_str(include_str!("../../../../../shared/icons.json")).expect("the icons");
        f.icons.into_iter().map(|(k, w)| (k, Icon { lines: w.lines.iter().map(|l| points(l)).collect(), fills: w.fills.iter().map(|l| points(l).0).collect(), rings: w.rings, dots: w.dots })).collect()
    })
}

pub fn draw(p: &Painter, rect: Rect, name: &str, color: Color32) {
    let Some(i) = all().get(name) else { return };
    let k = rect.width().min(rect.height()) / 24.0;
    let from = rect.center() - eframe::egui::vec2(12.0, 12.0) * k;
    let to = |q: &Pos2| from + q.to_vec2() * k;
    let wide = (1.7 * k).max(1.2);
    for f in &i.fills {
        p.add(Shape::convex_polygon(f.iter().map(to).collect(), color, Stroke::NONE));
    }
    for (l, closed) in &i.lines {
        let l: Vec<Pos2> = l.iter().map(to).collect();
        // Round ends, as the web app draws them.
        if !closed {
            [l[0], l[l.len() - 1]].iter().for_each(|e| {
                p.circle_filled(*e, wide / 2.0, color);
            });
        }
        p.add(if *closed { Shape::closed_line(l, PathStroke::new(wide, color)) } else { Shape::line(l, PathStroke::new(wide, color)) });
    }
    for [x, y, r] in &i.rings {
        p.circle_stroke(to(&pos2(*x, *y)), r * k, Stroke::new(wide, color));
    }
    for [x, y, r] in &i.dots {
        p.circle_filled(to(&pos2(*x, *y)), r * k, color);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_icon_can_be_drawn() {
        for (name, i) in super::all() {
            assert!(!(i.lines.is_empty() && i.fills.is_empty() && i.rings.is_empty()), "{name}");
            let every = i.lines.iter().map(|l| &l.0).chain(&i.fills);
            assert!(every.flatten().all(|p| p.x >= 2.0 && p.x <= 22.0 && p.y >= 2.0 && p.y <= 22.0), "{name}");
        }
        assert_eq!(super::points("M1 2L3 4L5 6Z").0.len(), 3);
    }
}
