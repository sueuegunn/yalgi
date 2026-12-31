//! グラフの 1 行分を描く。

use gpui::{Bounds, ContentMask, Hsla, PathBuilder, Pixels, Window, fill, point, px, rgb, size};

use crate::graph::RowGraph;

pub const LANE_WIDTH: f32 = 14.;
/// グラフの見える幅。枝が多くて収まらないときは、左右にスクロールする
pub const GRAPH_WIDTH: f32 = LANE_WIDTH * 14.;
const LINE_WIDTH: f32 = 2.;
/// 点が線から左右にはみ出す幅
const DOT_MARGIN: f32 = 2.;
/// 省略を表す 3 点の間隔と、線からはみ出す幅
const GAP_DOT_SPACING: f32 = 7.;
const GAP_DOT_MARGIN: f32 = 0.5;
/// グラフの後ろの色
pub const BACKGROUND: u32 = 0x1e2025;
/// 目立たせないものの濃さ
pub const DIM_OPACITY: f32 = 0.4;
const LANE_COLORS: [u32; 8] = [0x4f9cf9, 0xf2777a, 0x7bc77e, 0xf5b85a, 0xb48ef0, 0x4cc3c7, 0xf08fc0, 0xa3b04a];

/// 右へ `scroll` だけスクロールしたグラフの、左端から列の中心までの距離。見えない列なら `None`。
pub fn lane_center(lane: u16, scroll: f32) -> Option<f32> {
    let center = LANE_WIDTH * (f32::from(lane) + 0.5) - scroll;
    (0. ..GRAPH_WIDTH).contains(&center).then_some(center)
}

/// `dim` なら、背景に近づけて目立たなくした色。重なりが濃く見えないように、透かさずに混ぜる。
pub fn lane_color(lane: u16, dim: bool) -> Hsla {
    let mut color = rgb(LANE_COLORS[usize::from(lane) % LANE_COLORS.len()]);
    if dim {
        let background = rgb(BACKGROUND);
        let mix = |from: f32, to: f32| from + (to - from) * DIM_OPACITY;
        color.r = mix(background.r, color.r);
        color.g = mix(background.g, color.g);
        color.b = mix(background.b, color.b);
    }
    color.into()
}

fn to_device(value: f32, scale: f32) -> Pixels {
    px((value * scale).round() / scale)
}

/// 線の太さ
fn line_width(window: &Window) -> Pixels {
    to_device(LINE_WIDTH, window.scale_factor())
}

/// 列の中心。
///
/// 線と点は画面の画素に丸めて描かれる。丸めたあとも中心が揃うように、先に画素単位で決めておく。
fn lane_x(lane: u16, scroll: f32, bounds: Bounds<Pixels>, window: &Window) -> Pixels {
    let half = line_width(window) / 2.;
    window.pixel_snap(bounds.left() + px(LANE_WIDTH * (f32::from(lane) + 0.5) - scroll) - half) + half
}

/// 上端から下端まで素通りする線だけを描く。目立たせる線が上に重なるように、先に `dim` の線を描く。
pub fn paint_lines(lanes: &[u16], dim: &[u16], scroll: f32, bounds: Bounds<Pixels>, window: &mut Window) {
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        for is_dim in [true, false] {
            paint_lines_of(lanes, dim, is_dim, scroll, bounds, window);
        }
    });
}

fn paint_lines_of(lanes: &[u16], dim: &[u16], is_dim: bool, scroll: f32, bounds: Bounds<Pixels>, window: &mut Window) {
    let line = line_width(window);
    let visible =
        |lane: u16| (-LANE_WIDTH..GRAPH_WIDTH + LANE_WIDTH).contains(&(LANE_WIDTH * f32::from(lane) - scroll));
    for &lane in lanes.iter().filter(|lane| visible(**lane) && dim.contains(lane) == is_dim) {
        let origin = point(lane_x(lane, scroll, bounds, window) - line / 2., bounds.top());
        window.paint_quad(fill(Bounds::new(origin, size(line, bounds.size.height)), lane_color(lane, is_dim)));
    }
}

/// `gap` なら、コミットの点の代わりに、省略を表す縦の 3 点を描く。
pub fn paint_graph(graph: &RowGraph, gap: bool, scroll: f32, bounds: Bounds<Pixels>, window: &mut Window) {
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        for is_dim in [true, false] {
            paint_lines_of(&graph.passing, &graph.dim_above, is_dim, scroll, bounds, window);
            paint_node(graph, gap, is_dim, scroll, bounds, window);
        }
    });
}

/// コミットの点と、そこに出入りする線のうち、`is_dim` に合うものだけを描く。
fn paint_node(graph: &RowGraph, gap: bool, is_dim: bool, scroll: f32, bounds: Bounds<Pixels>, window: &mut Window) {
    let line = line_width(window);
    let scale = window.scale_factor();
    let device = |value: f32| to_device(value, scale);
    let (top, middle, bottom) = (bounds.top(), bounds.center().y, bounds.bottom());
    let node = point(lane_x(graph.node, scroll, bounds, window), middle);
    let dot = |center_y: Pixels, radius: Pixels, window: &mut Window| {
        let top = window.pixel_snap(center_y - radius);
        let area = Bounds::new(point(node.x - radius, top), size(radius * 2., radius * 2.));
        window.paint_quad(fill(area, lane_color(graph.node, is_dim)).corner_radii(radius));
    };
    if gap {
        if graph.dim_node == is_dim {
            for offset in [-GAP_DOT_SPACING, 0., GAP_DOT_SPACING] {
                dot(middle + px(offset), line / 2. + device(GAP_DOT_MARGIN), window);
            }
        }
        return;
    }
    let incoming = graph.incoming.iter().map(|lane| (*lane, top, graph.dim_above.contains(lane)));
    let outgoing = graph.outgoing.iter().map(|lane| (*lane, bottom, graph.dim_outgoing.contains(lane)));
    for (lane, y, _) in incoming.chain(outgoing).filter(|(_, _, dim)| *dim == is_dim) {
        if lane == graph.node {
            let area = Bounds::new(point(node.x - line / 2., y.min(middle)), size(line, bounds.size.height / 2.));
            window.paint_quad(fill(area, lane_color(lane, is_dim)));
            continue;
        }
        let mut path = PathBuilder::stroke(line);
        path.move_to(node);
        let x = lane_x(lane, scroll, bounds, window);
        path.curve_to(point(x, y), point(x, middle));
        if let Ok(path) = path.build() {
            window.paint_path(path, lane_color(lane.max(graph.node), is_dim));
        }
    }
    if graph.dim_node == is_dim {
        // 線の両側に同じ幅だけはみ出させる
        let radius = line / 2. + device(DOT_MARGIN);
        dot(node.y, radius, window);
    }
}
