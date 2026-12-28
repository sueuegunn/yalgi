//! グラフの 1 行分を描く。

use gpui::{Bounds, Hsla, PathBuilder, Pixels, Window, fill, point, px, rgb, size};

use crate::graph::RowGraph;

const LANE_WIDTH: f32 = 14.;
const MAX_VISIBLE_LANES: u16 = 14;
pub const GRAPH_WIDTH: f32 = LANE_WIDTH * MAX_VISIBLE_LANES as f32;
const LANE_COLORS: [u32; 8] = [0x4f9cf9, 0xf2777a, 0x7bc77e, 0xf5b85a, 0xb48ef0, 0x4cc3c7, 0xf08fc0, 0xa3b04a];

fn lane_color(lane: u16) -> Hsla {
    rgb(LANE_COLORS[usize::from(lane) % LANE_COLORS.len()]).into()
}

pub fn paint_graph(graph: &RowGraph, bounds: Bounds<Pixels>, window: &mut Window) {
    let x = |lane: u16| bounds.left() + px(LANE_WIDTH * (f32::from(lane) + 0.5));
    let (top, middle, bottom) = (bounds.top(), bounds.center().y, bounds.bottom());
    let line = px(2.);
    let visible = |lane: &&u16| **lane < MAX_VISIBLE_LANES;

    for &lane in graph.passing.iter().filter(visible) {
        let area = Bounds::new(point(x(lane) - line / 2., top), size(line, bounds.size.height));
        window.paint_quad(fill(area, lane_color(lane)));
    }
    if graph.node >= MAX_VISIBLE_LANES {
        return;
    }
    let node = point(x(graph.node), middle);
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
    let radius = px(4.5);
    let dot = Bounds::new(point(node.x - radius, node.y - radius), size(radius * 2., radius * 2.));
    window.paint_quad(fill(dot, lane_color(graph.node)).corner_radii(radius));
}
