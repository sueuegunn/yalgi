//! グラフの 1 行分を描く。

use gpui::{Bounds, Hsla, PathBuilder, Pixels, Window, fill, point, px, rgb, size};

use crate::graph::RowGraph;

const LANE_WIDTH: f32 = 14.;
const MAX_VISIBLE_LANES: u16 = 14;
pub const GRAPH_WIDTH: f32 = LANE_WIDTH * MAX_VISIBLE_LANES as f32;
const LINE_WIDTH: f32 = 2.;
/// 点が線から左右にはみ出す幅
const DOT_MARGIN: f32 = 2.;
/// 省略を表す 3 点の間隔と、線からはみ出す幅
const GAP_DOT_SPACING: f32 = 7.;
const GAP_DOT_MARGIN: f32 = 0.5;
const LANE_COLORS: [u32; 8] = [0x4f9cf9, 0xf2777a, 0x7bc77e, 0xf5b85a, 0xb48ef0, 0x4cc3c7, 0xf08fc0, 0xa3b04a];

/// グラフの左端から、列の中心までの距離。幅に収まらない列なら `None`。
pub fn lane_center(lane: u16) -> Option<f32> {
    (lane < MAX_VISIBLE_LANES).then(|| LANE_WIDTH * (f32::from(lane) + 0.5))
}

pub fn lane_color(lane: u16) -> Hsla {
    rgb(LANE_COLORS[usize::from(lane) % LANE_COLORS.len()]).into()
}

/// `gap` なら、コミットの点の代わりに、省略を表す縦の 3 点を描く。
pub fn paint_graph(graph: &RowGraph, gap: bool, bounds: Bounds<Pixels>, window: &mut Window) {
    // 線と点は画面の画素に丸めて描かれる。丸めたあとも中心が揃うように、先に画素単位で決めておく
    let scale = window.scale_factor();
    let device = |value: f32| px((value * scale).round() / scale);
    let line = device(LINE_WIDTH);
    let xs: [Pixels; MAX_VISIBLE_LANES as usize] = std::array::from_fn(|lane| {
        window.pixel_snap(bounds.left() + px(LANE_WIDTH * (lane as f32 + 0.5)) - line / 2.) + line / 2.
    });
    let x = |lane: u16| xs[usize::from(lane)];
    let (top, middle, bottom) = (bounds.top(), bounds.center().y, bounds.bottom());
    let visible = |lane: &&u16| **lane < MAX_VISIBLE_LANES;

    for &lane in graph.passing.iter().filter(visible) {
        let area = Bounds::new(point(x(lane) - line / 2., top), size(line, bounds.size.height));
        window.paint_quad(fill(area, lane_color(lane)));
    }
    if graph.node >= MAX_VISIBLE_LANES {
        return;
    }
    let node = point(x(graph.node), middle);
    let dot = |center_y: Pixels, radius: Pixels, window: &mut Window| {
        let top = window.pixel_snap(center_y - radius);
        let area = Bounds::new(point(node.x - radius, top), size(radius * 2., radius * 2.));
        window.paint_quad(fill(area, lane_color(graph.node)).corner_radii(radius));
    };
    if gap {
        for offset in [-GAP_DOT_SPACING, 0., GAP_DOT_SPACING] {
            dot(middle + px(offset), line / 2. + device(GAP_DOT_MARGIN), window);
        }
        return;
    }
    let ends = graph.incoming.iter().map(|lane| (lane, top)).chain(graph.outgoing.iter().map(|lane| (lane, bottom)));
    for (&lane, y) in ends.filter(|(lane, _)| **lane < MAX_VISIBLE_LANES) {
        if lane == graph.node {
            let area = Bounds::new(point(node.x - line / 2., y.min(middle)), size(line, bounds.size.height / 2.));
            window.paint_quad(fill(area, lane_color(lane)));
            continue;
        }
        let mut path = PathBuilder::stroke(line);
        path.move_to(node);
        path.curve_to(point(x(lane), y), point(x(lane), middle));
        if let Ok(path) = path.build() {
            window.paint_path(path, lane_color(lane.max(graph.node)));
        }
    }
    // 線の両側に同じ幅だけはみ出させる
    let radius = line / 2. + device(DOT_MARGIN);
    dot(node.y, radius, window);
}
