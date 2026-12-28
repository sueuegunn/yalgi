use std::{
    collections::HashMap,
    fmt::Write as _,
    ops::Range,
    path::PathBuf,
    time::{Duration, Instant},
};

use git2::Repository;
use gpui::{
    Bounds, Context, Hsla, PathBuilder, Pixels, ScrollStrategy, SharedString,
    UniformListScrollHandle, Window, canvas, div, fill, point, prelude::*, px, rgb, size,
    uniform_list,
};

use crate::{
    graph::RowGraph,
    history::{self, History},
};

const ROW_HEIGHT: f32 = 24.;
const LANE_WIDTH: f32 = 14.;
const MAX_VISIBLE_LANES: u16 = 14;
const INFO_CACHE_LIMIT: usize = 1000;
const LANE_COLORS: [u32; 8] = [
    0x4f9cf9, 0xf2777a, 0x7bc77e, 0xf5b85a, 0xb48ef0, 0x4cc3c7, 0xf08fc0, 0xa3b04a,
];

#[derive(Clone)]
struct RowText {
    summary: SharedString,
    author: SharedString,
    date: SharedString,
}

struct Bench {
    output: PathBuf,
    first_render: Option<Duration>,
    loaded: Option<Duration>,
    /// 裏での読み込みの開始と終了
    load_span: (Duration, Duration),
    last_frame: Option<Instant>,
    frames: Vec<Duration>,
}

pub struct HistoryView {
    repo: Option<Repository>,
    history: History,
    status: SharedString,
    selected: Option<usize>,
    texts: HashMap<usize, RowText>,
    scroll: UniformListScrollHandle,
    started: Instant,
    bench: Option<Bench>,
}

impl HistoryView {
    pub fn new(
        path: PathBuf,
        started: Instant,
        bench: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Self {
        let repo = Repository::discover(&path).ok();
        let task = cx.background_executor().spawn(async move {
            let load_started = started.elapsed();
            let result = history::load(&path);
            (result, load_started, started.elapsed())
        });
        cx.spawn(async move |this, cx| {
            let (result, load_started, load_finished) = task.await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(history) => {
                        this.status = format!("{} コミット", history.oids.len()).into();
                        this.history = history;
                    }
                    Err(error) => {
                        this.status = format!("開けませんでした: {}", error.message()).into()
                    }
                }
                if let Some(bench) = &mut this.bench {
                    bench.loaded = Some(this.started.elapsed());
                    bench.load_span = (load_started, load_finished);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();

        Self {
            repo,
            history: History::default(),
            status: "読み込み中…".into(),
            selected: None,
            texts: HashMap::new(),
            scroll: UniformListScrollHandle::new(),
            started,
            bench: bench.map(|output| Bench {
                output,
                first_render: None,
                loaded: None,
                load_span: Default::default(),
                last_frame: None,
                frames: Vec::new(),
            }),
        }
    }

    fn text(&mut self, row: usize) -> RowText {
        if let Some(text) = self.texts.get(&row) {
            return text.clone();
        }
        let info = self
            .repo
            .as_ref()
            .and_then(|repo| history::commit_info(repo, self.history.oids[row]).ok());
        let text = match info {
            Some(info) => RowText {
                summary: info.summary.into(),
                author: info.author.into(),
                date: info.date.into(),
            },
            None => RowText {
                summary: "(読み込めないコミット)".into(),
                author: "".into(),
                date: "".into(),
            },
        };
        if self.texts.len() >= INFO_CACHE_LIMIT {
            self.texts.clear();
        }
        self.texts.insert(row, text.clone());
        text
    }

    fn render_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<impl IntoElement + use<>> {
        let graphs = self.history.graph.rows(range.clone());
        range
            .zip(graphs)
            .map(|(row, graph)| {
                let text = self.text(row);
                let refs = self
                    .history
                    .refs
                    .get(&self.history.oids[row])
                    .cloned()
                    .unwrap_or_default();
                let selected = self.selected == Some(row);
                div()
                    .id(row)
                    .flex()
                    .items_center()
                    .w_full()
                    .h(px(ROW_HEIGHT))
                    .px_2()
                    .gap_2()
                    .whitespace_nowrap()
                    .when(selected, |this| this.bg(rgb(0x2f4a6d)))
                    .when(!selected, |this| this.hover(|this| this.bg(rgb(0x2a2d33))))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected = Some(row);
                        cx.notify();
                    }))
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| paint_graph(&graph, bounds, window),
                        )
                        .flex_none()
                        .w(px(LANE_WIDTH * f32::from(MAX_VISIBLE_LANES)))
                        .h_full(),
                    )
                    .children(refs.into_iter().take(3).map(|name| {
                        div()
                            .flex_none()
                            .px_1()
                            .rounded_sm()
                            .bg(rgb(0x3b5a3f))
                            .text_xs()
                            .child(name)
                    }))
                    .child(div().flex_1().min_w_0().truncate().child(text.summary))
                    .child(
                        div()
                            .flex_none()
                            .w(px(160.))
                            .truncate()
                            .text_color(rgb(0xa0a4ab))
                            .child(text.author),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(130.))
                            .text_color(rgb(0xa0a4ab))
                            .child(text.date),
                    )
            })
            .collect()
    }

    /// 計測モード: 毎フレーム 7 行ずつ送り、フレーム間隔を記録する。
    fn bench_step(&mut self, window: &mut Window) {
        const WARMUP: usize = 30;
        const FRAMES: usize = 900;
        let started = self.started;
        let Some(bench) = &mut self.bench else { return };
        bench.first_render.get_or_insert_with(|| started.elapsed());
        if bench.loaded.is_none() || bench.frames.len() >= FRAMES + WARMUP {
            return;
        }
        let now = Instant::now();
        if let Some(last) = bench.last_frame.replace(now) {
            bench.frames.push(now - last);
        }
        if bench.frames.len() < FRAMES + WARMUP {
            let row = (bench.frames.len() * 7) % self.history.graph.len().max(1);
            self.scroll.scroll_to_item_strict(row, ScrollStrategy::Top);
            window.request_animation_frame();
            return;
        }
        let mut frames = bench.frames[WARMUP..].to_vec();
        frames.sort();
        let ms = |d: Duration| d.as_secs_f64() * 1000.;
        let mut report = String::new();
        let _ = writeln!(
            report,
            "commits={} first_render_ms={:.0} load_start_ms={:.0} load_end_ms={:.0} loaded_ms={:.0} frame_p50_ms={:.2} p95={:.2} p99={:.2} max={:.2}",
            self.history.graph.len(),
            ms(bench.first_render.unwrap_or_default()),
            ms(bench.load_span.0),
            ms(bench.load_span.1),
            ms(bench.loaded.unwrap_or_default()),
            ms(frames[FRAMES / 2]),
            ms(frames[FRAMES * 95 / 100]),
            ms(frames[FRAMES * 99 / 100]),
            ms(frames[FRAMES - 1]),
        );
        if let Err(error) = std::fs::write(&bench.output, report) {
            self.status = format!("計測結果を書けませんでした: {error}").into();
        }
    }
}

impl Render for HistoryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.bench_step(window);
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(0x1e2025))
            .text_color(rgb(0xe3e5e8))
            .text_sm()
            .child(
                uniform_list(
                    "history",
                    self.history.graph.len(),
                    cx.processor(Self::render_rows),
                )
                .track_scroll(&self.scroll)
                .flex_1(),
            )
            .child(
                div()
                    .flex_none()
                    .px_2()
                    .py_1()
                    .bg(rgb(0x17191d))
                    .text_xs()
                    .child(self.status.clone()),
            )
    }
}

fn lane_color(lane: u16) -> Hsla {
    rgb(LANE_COLORS[usize::from(lane) % LANE_COLORS.len()]).into()
}

fn paint_graph(graph: &RowGraph, bounds: Bounds<Pixels>, window: &mut Window) {
    let x = |lane: u16| bounds.left() + px(LANE_WIDTH * (f32::from(lane) + 0.5));
    let (top, middle, bottom) = (bounds.top(), bounds.center().y, bounds.bottom());
    let line = px(2.);
    let visible = |lane: &&u16| **lane < MAX_VISIBLE_LANES;

    for &lane in graph.passing.iter().filter(visible) {
        let area = Bounds::new(
            point(x(lane) - line / 2., top),
            size(line, bounds.size.height),
        );
        window.paint_quad(fill(area, lane_color(lane)));
    }
    if graph.node >= MAX_VISIBLE_LANES {
        return;
    }
    let node = point(x(graph.node), middle);
    let ends = graph
        .incoming
        .iter()
        .map(|lane| (lane, top))
        .chain(graph.outgoing.iter().map(|lane| (lane, bottom)));
    for (&lane, y) in ends.filter(|(lane, _)| **lane < MAX_VISIBLE_LANES) {
        if lane == graph.node {
            let area = Bounds::new(
                point(node.x - line / 2., y.min(middle)),
                size(line, bounds.size.height / 2.),
            );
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
    let dot = Bounds::new(
        point(node.x - radius, node.y - radius),
        size(radius * 2., radius * 2.),
    );
    window.paint_quad(fill(dot, lane_color(graph.node)).corner_radii(radius));
}
