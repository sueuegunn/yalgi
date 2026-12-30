use std::{
    collections::HashMap,
    fmt::Write as _,
    ops::Range,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use futures::{StreamExt as _, channel::mpsc};
use git2::{Oid, Repository};
use gpui::{
    Context, Entity, FocusHandle, KeyDownEvent, ScrollStrategy, SharedString, UniformListScrollHandle, Window, canvas,
    div, prelude::*, px, rgb, uniform_list,
};

use crate::{
    date,
    graph::{self, CHUNK_ROWS, Chunk},
    graph_paint::{GRAPH_WIDTH, paint_graph},
    history::{self, Branch, Event, History, Refs},
    text_field::{FieldEvent, TextField},
};

const ROW_HEIGHT: f32 = 24.;
const INFO_CACHE_LIMIT: usize = 1000;
const DATE_CHARS: usize = 16;

#[derive(Clone)]
struct RowText {
    summary: SharedString,
    author: SharedString,
}

/// 飛び先。まだ読み込んでいない場所なら、届くまで待つ。
#[derive(Clone, Copy)]
enum Jump {
    Oldest,
    Commit(Oid),
    Time(i64),
}

enum LoadState {
    Loading,
    Finished,
    Failed(String),
}

struct Bench {
    output: PathBuf,
    first_render: Option<Duration>,
    first_rows: Option<Duration>,
    loaded: Option<Duration>,
    last_frame: Option<Instant>,
    /// 読み込み中の最も長いフレーム間隔
    loading_max: Duration,
    frames: Vec<Duration>,
}

pub struct HistoryView {
    path: PathBuf,
    /// 変更を確認している最中か
    refreshing: bool,
    repo: Option<Repository>,
    history: History,
    state: LoadState,
    selected: Option<Oid>,
    jump: Option<Jump>,
    texts: HashMap<Oid, RowText>,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
    date_field: Entity<TextField>,
    started: Instant,
    bench: Option<Bench>,
}

impl HistoryView {
    pub fn new(path: PathBuf, started: Instant, bench: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let repo = Repository::discover(&path).ok();
        let (sender, mut events) = mpsc::unbounded();
        let load_path = path.clone();
        let task = cx
            .background_executor()
            .spawn(async move { history::load(&load_path, &mut |event| sender.unbounded_send(event).is_ok()) });
        cx.spawn(async move |this, cx| {
            while let Some(event) = events.next().await {
                if this.update(cx, |this, cx| this.on_event(event, cx)).is_err() {
                    return;
                }
            }
            if let Err(error) = task.await {
                this.update(cx, |this, cx| {
                    this.state = LoadState::Failed(error.message().to_owned());
                    this.jump = None;
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();

        let date_field = cx.new(|cx| TextField::new("例: 2024-05-10", DATE_CHARS, date::normalize, cx));
        cx.subscribe(&date_field, |this, field, event, cx| match event {
            FieldEvent::Submitted => match date::parse_end(field.read(cx).text()) {
                Some(time) => this.jump_to(Jump::Time(time), cx),
                None => field.update(cx, |field, cx| {
                    field.invalid = true;
                    cx.notify();
                }),
            },
            FieldEvent::Cancelled => field.update(cx, |field, cx| field.set_text(String::new(), cx)),
            FieldEvent::Changed => {}
        })
        .detach();

        Self {
            path,
            refreshing: false,
            repo,
            history: History::default(),
            state: LoadState::Loading,
            selected: None,
            jump: None,
            texts: HashMap::new(),
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            date_field,
            started,
            bench: bench.map(|output| Bench {
                output,
                first_render: None,
                first_rows: None,
                loaded: None,
                last_frame: None,
                loading_max: Duration::ZERO,
                frames: Vec::new(),
            }),
        }
    }

    fn on_event(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Refs(refs) => self.history.refs = refs,
            Event::Append(chunks) => self.history.chunks.extend(chunks),
            Event::Replace(chunks) => self.replace_rows(chunks),
            Event::Finished => {
                self.state = LoadState::Finished;
                if let Some(bench) = &mut self.bench {
                    bench.loaded = Some(self.started.elapsed());
                }
            }
        }
        self.try_jump();
        cx.notify();
    }

    pub fn branches(&self) -> &[Branch] {
        &self.history.refs.branches
    }

    pub fn show_commit(&mut self, oid: Oid, cx: &mut Context<Self>) {
        self.jump_to(Jump::Commit(oid), cx);
    }

    /// 外で変更されていないか裏で確認し、変わっていれば読み直す。
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.refreshing || self.bench.is_some() || matches!(self.state, LoadState::Loading) {
            return;
        }
        self.refreshing = true;
        let path = self.path.clone();
        // 前回失敗していたら行が揃っていないので、必ず全体を読み直す
        let known = match self.state {
            LoadState::Failed(_) => Refs::default(),
            _ => self.history.refs.clone(),
        };
        let task = cx.background_executor().spawn(async move { history::check_update(&path, &known) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.refreshing = false;
                match result {
                    Ok(update) => {
                        if let Some(update) = update {
                            this.history.refs = update.refs;
                            if let Some(chunks) = update.chunks {
                                this.replace_rows(chunks);
                            }
                        }
                        if this.repo.is_none() {
                            this.repo = Repository::discover(&this.path).ok();
                            this.texts.clear();
                        }
                        this.state = LoadState::Finished;
                    }
                    Err(error) => this.state = LoadState::Failed(error.message().to_owned()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 行を並べ直しても、いま見ているコミットが同じ位置に残るようにする。
    fn replace_rows(&mut self, chunks: Vec<Arc<Chunk>>) {
        let handle = self.scroll.0.borrow().base_handle.clone();
        let mut offset = handle.offset();
        let top = (-offset.y / px(ROW_HEIGHT)).max(0.) as usize;
        let anchor = (top > 0 && top < self.history.len()).then(|| self.history.oid(top));
        self.history.chunks = chunks;
        if let Some(row) = anchor.and_then(|oid| self.history.row_of(oid)) {
            offset.y -= px(ROW_HEIGHT) * (row as f32 - top as f32);
            handle.set_offset(offset);
        }
    }

    fn jump_to(&mut self, jump: Jump, cx: &mut Context<Self>) {
        self.jump = Some(jump);
        self.try_jump();
        cx.notify();
    }

    fn jump_to_newest(&mut self, cx: &mut Context<Self>) {
        self.jump = None;
        self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn try_jump(&mut self) {
        let finished = !matches!(self.state, LoadState::Loading);
        let Some(last) = self.history.len().checked_sub(1) else {
            if finished {
                self.jump = None;
            }
            return;
        };
        let row = match self.jump {
            None => return,
            Some(Jump::Oldest) if finished => last,
            Some(Jump::Oldest) => return,
            Some(Jump::Commit(oid)) => match self.history.row_of(oid) {
                Some(row) => row,
                None => {
                    if finished {
                        self.jump = None;
                    }
                    return;
                }
            },
            Some(Jump::Time(time)) => {
                let row = self.history.row_at_time(time);
                // 日時の順は多少前後するので、余裕を持って先まで読めてから決める
                if !finished && row + CHUNK_ROWS > last {
                    return;
                }
                row.min(last)
            }
        };
        self.jump = None;
        self.selected = Some(self.history.oid(row));
        self.scroll.scroll_to_item_strict(row, ScrollStrategy::Center);
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "home" => self.jump_to_newest(cx),
            "end" => self.jump_to(Jump::Oldest, cx),
            _ => {}
        }
    }

    fn status(&self) -> String {
        let count = self.history.len();
        let waiting = if self.jump.is_some() { "（読み込みが届きしだい移動します）" } else { "" };
        match &self.state {
            LoadState::Loading => format!("読み込み中… {count} コミット{waiting}"),
            LoadState::Finished => format!("{count} コミット"),
            LoadState::Failed(error) => format!("読み込みに失敗しました: {error}（{count} コミットまで表示）"),
        }
    }

    fn text(&mut self, oid: Oid) -> RowText {
        if let Some(text) = self.texts.get(&oid) {
            return text.clone();
        }
        let info = self.repo.as_ref().and_then(|repo| history::commit_info(repo, oid).ok());
        let text = match info {
            Some(info) => RowText { summary: info.summary.into(), author: info.author.into() },
            None => RowText { summary: "(読み込めないコミット)".into(), author: "".into() },
        };
        if self.texts.len() >= INFO_CACHE_LIMIT {
            self.texts.clear();
        }
        self.texts.insert(oid, text.clone());
        text
    }

    fn render_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<impl IntoElement + use<>> {
        let gray = rgb(0xa0a4ab);
        let graphs = graph::rows(&self.history.chunks, range.clone());
        range
            .zip(graphs)
            .map(|(row, graph)| {
                let oid = self.history.oid(row);
                let text = self.text(oid);
                let date = date::format(self.history.time(row));
                let refs = self.history.refs.labels.get(&oid).cloned().unwrap_or_default();
                let selected = self.selected == Some(oid);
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
                        this.selected = Some(oid);
                        this.jump = None;
                        cx.notify();
                    }))
                    .child(
                        canvas(|_, _, _| (), move |bounds, _, window, _| paint_graph(&graph, bounds, window))
                            .flex_none()
                            .w(px(GRAPH_WIDTH))
                            .h_full(),
                    )
                    .children(
                        refs.into_iter()
                            .take(3)
                            .map(|name| div().flex_none().px_1().rounded_sm().bg(rgb(0x3b5a3f)).text_xs().child(name)),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(text.summary))
                    .child(div().flex_none().w(px(160.)).truncate().text_color(gray).child(text.author))
                    .child(div().flex_none().w(px(130.)).text_color(gray).child(date))
            })
            .collect()
    }

    /// 計測モード: 読み込み後、毎フレーム 7 行ずつ送り、フレーム間隔を記録する。
    fn bench_step(&mut self, window: &mut Window) {
        const WARMUP: usize = 30;
        const FRAMES: usize = 900;
        let started = self.started;
        let Some(bench) = &mut self.bench else { return };
        bench.first_render.get_or_insert_with(|| started.elapsed());
        if self.history.len() > 0 {
            bench.first_rows.get_or_insert_with(|| started.elapsed());
        }
        if bench.frames.len() >= FRAMES + WARMUP {
            return;
        }
        let now = Instant::now();
        let interval = bench.last_frame.replace(now).map(|last| now - last);
        if bench.loaded.is_none() {
            bench.loading_max = bench.loading_max.max(interval.unwrap_or_default());
            window.request_animation_frame();
            return;
        }
        bench.frames.extend(interval);
        if bench.frames.len() < FRAMES + WARMUP {
            let row = (bench.frames.len() * 7) % self.history.len().max(1);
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
            "commits={} first_render_ms={:.0} first_rows_ms={:.0} loaded_ms={:.0} loading_frame_max_ms={:.1} \
             frame_p50_ms={:.2} p95={:.2} p99={:.2} max={:.2}",
            self.history.len(),
            ms(bench.first_render.unwrap_or_default()),
            ms(bench.first_rows.unwrap_or_default()),
            ms(bench.loaded.unwrap_or_default()),
            ms(bench.loading_max),
            ms(frames[FRAMES / 2]),
            ms(frames[FRAMES * 95 / 100]),
            ms(frames[FRAMES * 99 / 100]),
            ms(frames[FRAMES - 1]),
        );
        if let Err(error) = std::fs::write(&bench.output, report) {
            self.state = LoadState::Failed(format!("計測結果を書けませんでした: {error}"));
        }
    }
}

fn button(id: &'static str, label: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .h(px(24.))
        .px_2()
        .rounded_sm()
        .bg(rgb(0x2f3239))
        .hover(|this| this.bg(rgb(0x3a3e46)))
        .cursor_pointer()
        .child(label)
}

impl Render for HistoryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.bench_step(window);
        let toolbar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .p_2()
            .bg(rgb(0x17191d))
            .child(button("newest", "最新へ").on_click(cx.listener(|this, _, _, cx| this.jump_to_newest(cx))))
            .child(button("oldest", "最古へ").on_click(cx.listener(|this, _, _, cx| this.jump_to(Jump::Oldest, cx))))
            .child(div().ml_2().child("日時へ移動"))
            .child(div().w(px(170.)).child(self.date_field.clone()));
        let list = uniform_list("history", self.history.len(), cx.processor(Self::render_rows))
            .track_scroll(&self.scroll)
            // 待っている間に自分でスクロールしたら、あとから勝手に動かさない
            .on_scroll(cx.listener(|this, _, _, cx| {
                if this.jump.take().is_some() {
                    cx.notify();
                }
            }))
            .flex_1();
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(0x1e2025))
            .text_color(rgb(0xe3e5e8))
            .text_sm()
            .child(toolbar)
            .child(list)
            .child(div().flex_none().px_2().py_1().bg(rgb(0x17191d)).text_xs().child(self.status()))
    }
}
