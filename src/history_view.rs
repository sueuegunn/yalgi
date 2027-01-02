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
    Along, AnyElement, App, Axis, Bounds, Context, DispatchPhase, Div, DragMoveEvent, EventEmitter, FocusHandle,
    FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ScrollDelta, ScrollEvent, SharedString, UniformListScrollHandle, Window, anchored, canvas, deferred, div, fill,
    point, prelude::*, px, rgb, rgba, size, svg, uniform_list,
};

use crate::{
    app_view::SIDEBAR_WIDTH,
    columns::{self, Column, Columns, Layout},
    date::Date,
    fonts,
    graph::{self, Highlight, RowGraph},
    graph_paint::{BACKGROUND, DIM_OPACITY, LANE_WIDTH, lane_center, lane_color, paint_graph, paint_lines},
    history::{self, Branch, Event, History, Label, LabelKind, RefName, Refs},
    lines::{self, Line, Lines},
    overview::Overview,
    remote_tags::{self, RemoteTags},
    scrollbar::{self, Wheel},
    settings::{Settings, ViewMode},
    toolbar::TOOLBAR_HEIGHT,
};

const ROW_HEIGHT: f32 = 24.;
/// 名前の左右の余白と、名前どうしの間隔
const NAME_PADDING: f32 = 4.;
/// タグはカプセルの形にするので、丸い端に中身が寄りすぎないように広げる
const TAG_PADDING: f32 = 7.;
const NAME_GAP: f32 = 4.;
const NAME_SIZE: f32 = 12.;
/// 名前に付けるアイコンの大きさと、文字との間隔
const ICON_SIZE: f32 = 12.;
const ICON_GAP: f32 = 3.;
/// 行の左右の余白と、グラフと文字の間隔
const ROW_PADDING: f32 = 8.;
const ROW_GAP: f32 = columns::GAP;
/// 切り替えなどを置く、いちばん下の帯の高さ
const FOOTER_HEIGHT: f32 = 34.;
const HASH_CHARS: usize = 8;
/// 幹として扱うブランチ
const TRUNK_NAMES: [&str; 5] = ["main", "master", "origin/HEAD", "origin/main", "origin/master"];
/// 選択中のブランチ名の色
pub const BRANCH_COLOR: u32 = 0xf5b85a;
/// 名前の背景の色。2 つ目はマウスを乗せたとき。両方にある名前は、黄と青を混ぜた緑にする
const LOCAL_COLORS: (u32, u32) = (0x7d5a17, 0x96702a);
const REMOTE_COLORS: (u32, u32) = (0x2c5c94, 0x3d72b0);
const BOTH_COLORS: (u32, u32) = (0x37703f, 0x488a51);
const INFO_CACHE_LIMIT: usize = 1000;

#[derive(Clone)]
struct RowText {
    summary: SharedString,
    author: SharedString,
    email: SharedString,
    committer: SharedString,
    /// 読めなかったコミットでは `None`
    author_date: Option<Date>,
}

/// 列の境目をつかんでいる状態
struct Resize {
    /// 幅を変える列。`None` ならグラフ
    column: Option<Column>,
    /// 右へ動かすと広がるなら 1、狭まるなら -1
    direction: f32,
    /// つかんだときの、マウスの横の位置と列の幅
    from: Pixels,
    width: f32,
    /// ほかの列を押し出さずに広げられる幅
    max: f32,
    /// つかむ前の設定。幅が足りずに隠れていた列が、動かしている途中で現れないように、離すまで外しておく
    before: Columns,
}

/// ドラッグしている列の見出し。マウスに付いて動く見た目も兼ねる
#[derive(Clone)]
struct DraggedColumn {
    index: usize,
    column: Column,
    /// つかんだところの、見出しの左端からの距離
    grabbed: Pixels,
}

impl Render for DraggedColumn {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // ウィンドウの中身とは別に描かれるので、文字の設定を引き継がない
        // 広い列のどこをつかんでも、マウスのそばに出す
        div().pl((self.grabbed - px(12.)).max(px(0.))).child(
            div()
                .font(fonts::ui())
                .text_xs()
                .text_color(rgb(0xe3e5e8))
                .px_2()
                .py_1()
                .rounded_sm()
                .bg(rgb(0x3a3e46))
                .opacity(0.85)
                .child(self.column.label()),
        )
    }
}

/// 飛び先。まだ読み込んでいない場所なら、届くまで待つ。
#[derive(Clone, Copy)]
enum Jump {
    Oldest,
    Commit(Oid),
}

/// スクロールバーのつまみをつかんでいる状態
#[derive(Clone, Copy)]
struct BarDrag {
    axis: Axis,
    /// つまみの始まりから、つかんだところまで
    grab: f32,
    /// つかんだときの全体の長さ。動かしている間に変わっても、つまみが飛ばないように使い続ける
    total: f32,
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
    /// 読んでいる最中に変更を確認するよう頼まれたので、終わったらもう一度確認するか
    refresh_again: bool,
    /// 中身が変わったときだけ差し替える
    remote_tags: Arc<RemoteTags>,
    /// リモートにタグを問い合わせている最中か
    fetching_tags: bool,
    repo: Option<Repository>,
    history: History,
    settings: Settings,
    /// 概略モードで並べる行。読み込みが終わるまでと、通常モードの間は空
    overview: Overview,
    lines: Lines,
    /// 名前を並べられる幅。まだ描いていなければ 0
    names_width: f32,
    /// いまのウィンドウの幅で出せる列
    layout: Layout,
    resize: Option<Resize>,
    /// ドラッグ中の列を離したら入る、すき間の番号。離しても並びが変わらないなら `None`
    drop_gap: Option<usize>,
    /// 出す列を選ぶメニューの位置。閉じていれば `None`
    menu: Option<Point<Pixels>>,
    /// 名前の付いたコミットごとに、名前を並べる各行がどこで終わるか
    name_ends: HashMap<Oid, Vec<usize>>,
    /// チェックアウト中のブランチに使う書体かどうかも分けた、文字の幅
    char_widths: HashMap<(char, bool), f32>,
    state: LoadState,
    /// 目立たせているブランチかタグの名前と、その履歴
    branch: Option<(RefName, Highlight)>,
    selected: Option<Oid>,
    jump: Option<Jump>,
    texts: HashMap<Oid, RowText>,
    scroll: UniformListScrollHandle,
    /// 一覧に欠けずに収まる行の数
    visible_lines: usize,
    /// グラフを右へスクロールした長さ
    graph_scroll: f32,
    /// いま見えている行の枝が、すべて収まる幅
    graph_content: f32,
    bar_drag: Option<BarDrag>,
    /// マウスが、一覧の見えている範囲の何行目にあるか
    mouse_line: Option<usize>,
    wheel: Wheel,
    pub focus: FocusHandle,
    started: Instant,
    bench: Option<Bench>,
}

/// 表示の切り替え
pub struct SettingsChanged(pub Settings);

impl EventEmitter<SettingsChanged> for HistoryView {}

impl HistoryView {
    pub fn new(
        path: PathBuf,
        settings: Settings,
        started: Instant,
        bench: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Self {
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
                    this.change_rows(Self::update_overview);
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();

        Self {
            path,
            refreshing: false,
            refresh_again: false,
            remote_tags: Arc::default(),
            fetching_tags: false,
            repo,
            history: History::default(),
            settings,
            overview: Overview::default(),
            lines: Lines::default(),
            names_width: 0.,
            layout: Layout::default(),
            resize: None,
            drop_gap: None,
            menu: None,
            name_ends: HashMap::new(),
            char_widths: HashMap::new(),
            state: LoadState::Loading,
            branch: None,
            selected: None,
            jump: None,
            texts: HashMap::new(),
            scroll: UniformListScrollHandle::new(),
            visible_lines: 0,
            graph_scroll: 0.,
            graph_content: 0.,
            bar_drag: None,
            mouse_line: None,
            wheel: Wheel::default(),
            focus: cx.focus_handle(),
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
            Event::Refs(refs) => {
                self.history.refs = refs;
                self.name_ends = self.wrap_names(cx);
                self.fetch_remote_tags(cx);
            }
            Event::Append(chunks) => {
                self.history.chunks.extend(chunks);
                self.extend_lines();
            }
            Event::Replace(chunks) => self.change_rows(|this| this.history.chunks = chunks),
            Event::Finished => {
                self.state = LoadState::Finished;
                if self.settings.view == ViewMode::Overview {
                    self.change_rows(Self::update_overview);
                } else {
                    // 読み込み中に選んだブランチは、途中までしか調べていない
                    self.reset_branch(self.branch.as_ref().map(|(name, _)| name.clone()));
                }
                if let Some(bench) = &mut self.bench {
                    bench.loaded = Some(self.started.elapsed());
                }
                if std::mem::take(&mut self.refresh_again) {
                    self.refresh(cx);
                }
            }
        }
        self.try_jump();
        cx.notify();
    }

    pub fn remote_tags(&self) -> &Arc<RemoteTags> {
        &self.remote_tags
    }

    pub fn branches(&self) -> &Arc<[Branch]> {
        &self.history.refs.branches
    }

    pub fn show_commit(&mut self, oid: Oid, cx: &mut Context<Self>) {
        self.jump_to(Jump::Commit(oid), cx);
    }

    /// 外で変更されていないか裏で確認し、変わっていれば読み直す。
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.bench.is_some() {
            return;
        }
        if self.refreshing || matches!(self.state, LoadState::Loading) {
            self.refresh_again = true;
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
                            this.change_rows(|this| {
                                this.history.refs = update.refs;
                                this.name_ends = this.wrap_names(cx);
                                if let Some(chunks) = update.chunks {
                                    this.history.chunks = chunks;
                                }
                                this.update_overview();
                            });
                        }
                        if this.repo.is_none() {
                            this.repo = Repository::discover(&this.path).ok();
                            this.texts.clear();
                        }
                        this.state = LoadState::Finished;
                        this.fetch_remote_tags(cx);
                    }
                    Err(error) => this.state = LoadState::Failed(error.message().to_owned()),
                }
                if std::mem::take(&mut this.refresh_again) {
                    this.refresh(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// どのタグがリモートにあるかを、裏で問い合わせる。
    fn fetch_remote_tags(&mut self, cx: &mut Context<Self>) {
        if self.fetching_tags || self.bench.is_some() {
            return;
        }
        self.fetching_tags = true;
        let path = self.path.clone();
        let task = cx.background_executor().spawn(async move { remote_tags::fetch(&path) });
        cx.spawn(async move |this, cx| {
            let tags = task.await;
            this.update(cx, |this, cx| {
                this.fetching_tags = false;
                let mut updated = RemoteTags::clone(&this.remote_tags);
                updated.update(tags);
                if updated != *this.remote_tags {
                    this.remote_tags = Arc::new(updated);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// いま並べている行
    fn shown(&self) -> &History {
        match self.settings.view {
            ViewMode::Full => &self.history,
            ViewMode::Overview => &self.overview.rows,
        }
    }

    fn update_overview(&mut self) {
        self.overview = match (self.settings.view, &self.state) {
            // 分岐元かどうかは、すべての子が揃うまで決まらない
            (ViewMode::Full, _) | (_, LoadState::Loading) => Overview::default(),
            (ViewMode::Overview, _) => Overview::new(&self.history, &self.history.refs.labels),
        };
    }

    fn set_settings(&mut self, settings: Settings, cx: &mut Context<Self>) {
        if self.settings == settings {
            return;
        }
        self.change_rows(|this| {
            let view = std::mem::replace(&mut this.settings, settings).view;
            if view != settings.view {
                this.update_overview();
            }
        });
        cx.emit(SettingsChanged(settings));
        cx.notify();
    }

    /// 名前が途中で切れないように、幅に合わせて行に分ける。
    fn wrap_names(&mut self, cx: &App) -> HashMap<Oid, Vec<usize>> {
        let max = if self.names_width > 0. { self.names_width } else { f32::INFINITY };
        let text_system = cx.text_system();
        let [normal, current] = [fonts::ui(), fonts::ui().bold().italic()].map(|font| text_system.resolve_font(&font));
        let char_widths = &mut self.char_widths;
        let mut measure = |label: &Label| {
            let font = if label.current { current } else { normal };
            let text: f32 = label
                .name
                .chars()
                .map(|c| {
                    *char_widths
                        .entry((c, label.current))
                        .or_insert_with(|| text_system.layout_width(font, px(NAME_SIZE), c).into())
                })
                .sum();
            text.ceil() + 1. + name_padding(label) * 2. + (ICON_SIZE + ICON_GAP) * icons(label).count() as f32
        };
        let labels = &self.history.refs.labels;
        labels.iter().map(|(oid, names)| (*oid, lines::wrap(names.iter().map(&mut measure), NAME_GAP, max))).collect()
    }

    /// ウィンドウの幅や出す列が変わったら、列の幅を決め直し、名前を並べ直す。
    fn fit_columns(&mut self, window: &Window, cx: &App) {
        let list_width = f32::from(window.viewport_size().width) - SIDEBAR_WIDTH;
        let row = list_width - ROW_PADDING * 2.;
        self.layout = self.settings.columns.fit(row);
        let message = self.layout.start(Column::Message).unwrap_or_default();
        let width = if self.settings.names_row {
            // 上端に固定する年月日と重ならないように、日時の列の手前で折り返す
            let date = self.layout.start(Column::Date).filter(|date| *date > message);
            date.map_or(row, |date| date - ROW_GAP) - message
        } else {
            // コミットメッセージと並べるときは、メッセージの列の半分まで使う
            self.layout.width(Column::Message).unwrap_or_default() / 2.
        };
        let width = width.max(1.);
        if self.names_width == width {
            return;
        }
        self.names_width = width;
        let name_ends = self.wrap_names(cx);
        if name_ends != self.name_ends {
            self.change_rows(|this| this.name_ends = name_ends);
        }
    }

    /// `name` に関連するコミットを調べ直す。もう無い名前なら、目立たせるのをやめる。
    fn reset_branch(&mut self, name: Option<RefName>) {
        self.branch = name.and_then(|name| {
            let labels = &self.history.refs.labels;
            let (tip, _) = labels.iter().find(|(_, names)| names.iter().any(|label| label.matches(&name)))?;
            let is_trunk = |names: &[Label]| names.iter().any(|label| TRUNK_NAMES.iter().any(|name| label.is(name)));
            let trunks: Vec<_> = labels.iter().filter(|(_, names)| is_trunk(names)).map(|(oid, _)| *oid).collect();
            let highlight = Highlight::new(&self.shown().chunks, *tip, &trunks);
            Some((name, highlight))
        });
    }

    pub fn branch(&self) -> Option<&RefName> {
        self.branch.as_ref().map(|(name, _)| name)
    }

    /// ブランチかタグを選んで目立たせる。選択中のものなら解除する。解除したら `false` を返す。
    pub fn toggle_branch(&mut self, name: RefName, cx: &mut Context<Self>) -> bool {
        let name = (self.branch() != Some(&name)).then_some(name);
        self.reset_branch(name);
        cx.notify();
        self.branch.is_some()
    }

    /// 増えたコミットのぶん、画面の行を増やす。
    fn extend_lines(&mut self) {
        let mut lines = std::mem::take(&mut self.lines);
        let shown = self.shown();
        lines.extend(shown.len(), |row| match self.name_ends.get(&shown.oid(row)) {
            // 最後の名前の行は、すぐ下の省略した行と 1 行にまとめる
            Some(ends) if self.settings.names_row && !self.is_gap(row) => {
                ends.len() - usize::from(self.is_gap(row + 1))
            }
            _ => 0,
        });
        self.lines = lines;
    }

    /// 画面のいちばん上に出ている行
    fn top_line(&self) -> usize {
        let offset = self.scroll.0.borrow().base_handle.offset();
        (-offset.y / px(ROW_HEIGHT)).round().max(0.) as usize
    }

    /// 行の上端が、いつも一覧の上端に揃うようにスクロールする。最後の行まで来たら、余った高さは下に空ける。
    fn set_top_line(&self, line: usize) {
        let line = line.min(self.lines.len().saturating_sub(self.visible_lines));
        let handle = self.scroll.0.borrow().base_handle.clone();
        handle.set_offset(point(px(0.), px(-ROW_HEIGHT * line as f32)));
    }

    fn on_scroll(&mut self, delta: ScrollDelta, cx: &mut Context<Self>) {
        let (x, y) = match delta {
            ScrollDelta::Lines(delta) => (delta.x * LANE_WIDTH, delta.y * ROW_HEIGHT),
            ScrollDelta::Pixels(delta) => (delta.x.into(), delta.y.into()),
        };
        if x.abs() > y.abs() {
            // いまの位置より右に枝がなくても、勝手に戻さない
            let end = (self.graph_content - self.layout.graph).max(self.graph_scroll);
            self.graph_scroll = (self.graph_scroll - x).clamp(0., end);
            return cx.notify();
        }
        let line = self.wheel.scroll(self.top_line(), delta, ROW_HEIGHT);
        self.set_top_line(line);
        // 待っている間に自分でスクロールしたら、あとから勝手に動かさない
        self.jump = None;
        cx.notify();
    }

    fn measure_graph(&mut self) {
        let end = (self.top_line() + self.visible_lines + 1).min(self.lines.len());
        let top = self.top_line().min(end);
        self.graph_content = if top == end {
            0.
        } else {
            let rows = self.lines.at(top).row()..self.lines.at(end - 1).row() + 1;
            let last = graph::rows(&self.shown().chunks, rows, None).iter().map(RowGraph::last_lane).max();
            LANE_WIDTH * last.map_or(0., |lane| f32::from(lane) + 1.)
        };
    }

    /// スクロールバー。動かす必要がなければ `None`
    fn render_bar(&self, axis: Axis, cx: &mut Context<Self>) -> Option<Div> {
        let (shown, total, position) = match axis {
            Axis::Horizontal => {
                let shown = self.layout.graph;
                (shown, self.graph_content.max(self.graph_scroll + shown), self.graph_scroll)
            }
            Axis::Vertical => (self.visible_lines as f32, self.lines.len() as f32, self.top_line() as f32),
        };
        let drag = self.bar_drag.filter(|drag| drag.axis == axis);
        let total = drag.map_or(total, |drag| drag.total);
        if total <= shown {
            return None;
        }
        let view = cx.entity();
        // 軸に沿った、バーの始まりからの距離と、バーの長さ
        let along = move |position: Point<Pixels>, bounds: Bounds<Pixels>| -> f32 {
            (position.along(axis) - bounds.origin.along(axis)).into()
        };
        let bar = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let track: f32 = bounds.size.along(axis).into();
                let Some((start, length)) = scrollbar::thumb(track, shown, total, position) else { return };
                let area = match axis {
                    Axis::Horizontal => {
                        Bounds::new(point(bounds.left() + px(start), bounds.top() + px(1.)), size(px(length), px(4.)))
                    }
                    Axis::Vertical => {
                        Bounds::new(point(bounds.right() - px(7.), bounds.top() + px(start)), size(px(6.), px(length)))
                    }
                };
                let color = if drag.is_some() { rgb(0x8a909c) } else { rgb(0x555b66) };
                window.paint_quad(fill(area, color).corner_radii(px(2.)));

                let pressed = view.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture
                        || event.button != MouseButton::Left
                        || !bounds.contains(&event.position)
                        || pressed.read(cx).menu.is_some()
                    {
                        return;
                    }
                    // 下にある行を選ばない
                    cx.stop_propagation();
                    let at = along(event.position, bounds);
                    // つまみの外を押したら、そこがつまみの真ん中になるように動かす
                    let grab = if (start..start + length).contains(&at) { at - start } else { length / 2. };
                    pressed.update(cx, |this, cx| {
                        this.bar_drag = Some(BarDrag { axis, grab, total });
                        this.drag_bar(axis, scrollbar::position_at(track, shown, total, at - grab), cx);
                    });
                });
                let Some(drag) = drag else { return };
                let moved = view.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    moved.update(cx, |this, cx| {
                        if event.pressed_button == Some(MouseButton::Left) {
                            let start = along(event.position, bounds) - drag.grab;
                            this.drag_bar(axis, scrollbar::position_at(track, shown, total, start), cx);
                        } else {
                            // ウィンドウの外で離した
                            this.bar_drag = None;
                            cx.notify();
                        }
                    });
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        view.update(cx, |this, cx| {
                            this.bar_drag = None;
                            cx.notify();
                        });
                    }
                });
            },
        );
        let place = div().absolute().top_0().child(bar.size_full());
        Some(match axis {
            Axis::Horizontal => place.left(px(ROW_PADDING)).w(px(self.layout.graph)).h(px(8.)),
            Axis::Vertical => place.right_0().h_full().w(px(ROW_PADDING)),
        })
    }

    fn drag_bar(&mut self, axis: Axis, position: f32, cx: &mut Context<Self>) {
        match axis {
            Axis::Horizontal => self.graph_scroll = position,
            Axis::Vertical => {
                self.set_top_line(position.round() as usize);
                self.jump = None;
            }
        }
        cx.notify();
    }

    fn set_mouse_line(&mut self, line: Option<usize>, cx: &mut Context<Self>) {
        if self.mouse_line != line {
            self.mouse_line = line;
            cx.notify();
        }
    }

    /// 行を入れ替えても、いま見ているコミットが同じ位置に残るようにする。
    fn change_rows(&mut self, change: impl FnOnce(&mut Self)) {
        let top = self.top_line();
        let old = History { chunks: self.shown().chunks.clone(), ..Default::default() };
        let old_lines = std::mem::take(&mut self.lines);
        change(self);
        self.lines = Lines::default();
        self.extend_lines();
        self.reset_branch(self.branch.as_ref().map(|(name, _)| name.clone()));

        let new = self.shown();
        // 選択中のコミットが見えていれば、それを優先する
        let selected = self.selected.and_then(|oid| {
            let mut visible =
                (top..(top + self.visible_lines).min(old_lines.len())).map(|line| old_lines.at(line).row());
            let row = visible.find(|row| old.oid(*row) == oid)?;
            Some((row, new.row_of(oid)?))
        });
        let anchor = selected.or_else(|| {
            // 先頭を見ていたなら、先頭のままにする
            let top = (top > 0 && top < old_lines.len()).then(|| old_lines.at(top).row())?;
            new.row_of(old.oid(top)).map(|row| (top, row)).or_else(|| {
                // 省かれて無くなったなら、その下で最初に残っているものに合わせる
                let rows: HashMap<Oid, usize> = (0..new.len()).map(|row| (new.oid(row), row)).collect();
                (top..old.len()).find_map(|row| Some((row, *rows.get(&old.oid(row))?)))
            })
        });
        if let Some((from, to)) = anchor {
            self.set_top_line((top + self.lines.line_of(to)).saturating_sub(old_lines.line_of(from)));
        }
    }

    /// どちらか一方だけを選べる、表示の切り替え
    /// ブランチ名やタグ名に 1 行を使うかどうかのチェックボックス
    fn render_names_row(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let checked = self.settings.names_row;
        div()
            .id("names-row")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .px_2()
            .cursor_pointer()
            .text_color(rgb(0xa0a4ab))
            .hover(|this| this.text_color(rgb(0xe3e5e8)))
            .on_click(cx.listener(|this, _, _, cx| {
                let names_row = !this.settings.names_row;
                this.set_settings(Settings { names_row, ..this.settings }, cx)
            }))
            .child(render_checkbox(checked))
            .child("Branches below")
    }

    /// `range` 番目の名前。押すと、その名前を目立たせる。
    fn render_names(&self, oid: Oid, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let names = self.history.refs.labels[&oid][range].iter().cloned().enumerate();
        names
            .map(|(index, label)| {
                let active = self.branch().is_some_and(|name| label.matches(name));
                let (color, hover) = match label.kind {
                    LabelKind::Local if label.remote.is_some() => BOTH_COLORS,
                    LabelKind::Local => LOCAL_COLORS,
                    LabelKind::Remote => REMOTE_COLORS,
                    LabelKind::Tag if self.remote_tags.has(&label.name) => BOTH_COLORS,
                    LabelKind::Tag if self.remote_tags.lacks(&label.name) => LOCAL_COLORS,
                    // リモートにもあるか、まだわからないタグと、どちらでもない `HEAD`
                    LabelKind::Tag | LabelKind::Head => (0x4a4e57, 0x5e636e),
                };
                let text = if active { rgb(0x17191d) } else { rgb(0xe3e5e8) };
                let icons = icons(&label).map(|data| svg().flex_none().data(data).size(px(ICON_SIZE)).text_color(text));
                let (name, current) = (label.name.clone(), label.current);
                // 1 つで幅を超える名前だけは、末尾を省略する
                div()
                    .id(index)
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(ICON_GAP))
                    .max_w(px(self.names_width))
                    .px(px(name_padding(&label)))
                    .map(|this| if label.kind == LabelKind::Tag { this.rounded_full() } else { this.rounded_sm() })
                    .cursor_pointer()
                    .text_color(text)
                    .when(active, |this| this.bg(rgb(BRANCH_COLOR)))
                    .when(!active, |this| this.bg(rgb(color)).hover(|this| this.bg(rgb(hover))))
                    .text_size(px(NAME_SIZE))
                    .when(current, |this| this.font_weight(FontWeight::BOLD).italic())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        // まとめたリモートの名前で選んであっても、もう一度押せば解除する
                        let selected = this.branch().filter(|name| label.matches(name)).cloned();
                        let tag = label.kind == LabelKind::Tag;
                        let name = selected.unwrap_or_else(|| RefName { name: label.name.clone(), tag });
                        this.toggle_branch(name, cx);
                    }))
                    .children(icons)
                    .child(div().min_w_0().truncate().child(name))
                    // 名前の大きさが変わらないように、枠は上に重ねる
                    .when(current, |this| {
                        this.child(div().absolute().inset_0().rounded_sm().border_1().border_color(rgb(0xffffff)))
                    })
                    .into_any_element()
            })
            .collect()
    }

    fn start_resize(&mut self, index: usize, from: Pixels, cx: &mut Context<Self>) {
        let (column, direction) = self.layout.resized_by(index);
        let width = column.map_or(Some(self.layout.graph), |column| self.layout.width(column)).unwrap_or_default();
        let before = self.settings.columns;
        self.settings.columns = before.freeze(&self.layout);
        self.resize = Some(Resize { column, direction, from, width, max: width + self.layout.spare(), before });
        cx.notify();
    }

    fn resize_column(&mut self, to: Pixels, cx: &mut Context<Self>) {
        let Some(resize) = &self.resize else { return };
        let width = resize.width + f32::from(to - resize.from) * resize.direction;
        self.settings.columns.set_width(resize.column, width.min(resize.max));
        cx.notify();
    }

    fn finish_resize(&mut self, cx: &mut Context<Self>) {
        let Some(resize) = self.resize.take() else { return };
        self.settings.columns = self.settings.columns.show_same(&resize.before);
        cx.emit(SettingsChanged(self.settings));
        cx.notify();
    }

    fn drop_column(&mut self, dragged: &DraggedColumn, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(gap) = self.drop_gap.take() {
            let next = self.layout.columns.get(gap).map(|(column, _)| *column);
            let columns = self.settings.columns.move_before(dragged.column, next);
            self.set_settings(Settings { columns, ..self.settings }, cx);
        }
        cx.notify();
    }

    /// 列の見出し。ドラッグで並べ替え、境目のドラッグで幅を変える。
    fn render_header(&self, cx: &mut Context<Self>) -> Div {
        let gap = self.drop_gap.filter(|_| cx.has_active_drag());
        let count = self.layout.columns.len();
        let columns: Vec<_> = self
            .layout
            .columns
            .iter()
            .enumerate()
            .map(|(index, (column, width))| {
                // 列の境目は、列どうしの間隔の真ん中に引く
                let line = || div().absolute().top_0().h_full();
                let left = px(-ROW_GAP / 2.);
                let mark = || line().w(px(2.)).bg(rgb(0x4f9cf9));
                let handle = line()
                    .left(left - px(4.))
                    .w(px(9.))
                    .cursor_col_resize()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            // 見出しのドラッグを始めない
                            cx.stop_propagation();
                            this.start_resize(index, event.position.x, cx);
                        }),
                    )
                    .child(line().left(px(4.)).w(px(1.)).bg(rgb(0x3a3e46)));
                let dragged = DraggedColumn { index, column: *column, grabbed: px(0.) };
                div()
                    .id(column.label())
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h_full()
                    .w(px(*width))
                    .on_drag(dragged, |dragged, grabbed, _, cx| {
                        cx.new(|_| DraggedColumn { grabbed: grabbed.x, ..dragged.clone() })
                    })
                    .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<DraggedColumn>, _, cx| {
                        // 列どうしの間隔の上でも、どちらかの列にあるとみなす
                        if event.bounds.dilate(px(ROW_GAP / 2.)).contains(&event.event.position) {
                            // 隣の列に入ったら、そこで入れ替わるように、列の向こう側に入れる
                            let from = event.drag(cx).index;
                            this.drop_gap = (index != from).then_some(index + usize::from(index > from));
                            cx.notify();
                        }
                    }))
                    .child(div().flex_1().min_w_0().truncate().child(column.label()))
                    .child(handle)
                    .when(gap == Some(index), |this| this.child(mark().left(left)))
                    .when(index + 1 == count && gap == Some(count), |this| this.child(mark().right(left)))
            })
            .collect();
        div()
            .flex()
            .flex_none()
            .w_full()
            .h(px(ROW_HEIGHT))
            .px(px(ROW_PADDING))
            .gap(px(ROW_GAP))
            .bg(rgb(0x17191d))
            .border_b_1()
            .border_color(rgb(0x3a3e46))
            .text_xs()
            .text_color(rgb(0xa0a4ab))
            // 列より先に呼ばれる。列の上なら、このあと列が決め直す
            .on_drag_move(cx.listener(|this, _: &DragMoveEvent<DraggedColumn>, _, cx| {
                this.drop_gap = None;
                cx.notify();
            }))
            .on_drop(cx.listener(Self::drop_column))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .w(px(self.layout.graph))
                    .child(div().truncate().child("Graph tree")),
            )
            .children(columns)
    }

    /// 見出しを右クリックしたところに出す、列を選ぶメニュー。続けて選べるように、選んでも閉じない。
    fn render_menu(&self, position: Point<Pixels>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let gray = rgb(0xa0a4ab);
        let items = Column::ALL.into_iter().filter(|it| *it != Column::Message).map(|column| {
            let checked = self.settings.columns.contains(column);
            let hidden = checked && self.layout.width(column).is_none();
            div()
                .id(column.label())
                .flex()
                .items_center()
                .gap_2()
                .h(px(26.))
                .px_2()
                .rounded_sm()
                .cursor_pointer()
                .hover(|this| this.bg(rgb(0x3a3e46)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let columns = this.settings.columns.toggle(column);
                    this.set_settings(Settings { columns, ..this.settings }, cx)
                }))
                .child(render_checkbox(checked))
                .child(div().flex_1().child(column.label()))
                .when(hidden, |this| this.child(div().text_color(gray).child("no room")))
        });
        let menu = div()
            .occlude()
            .flex()
            .flex_col()
            .w(px(180.))
            .p_1()
            .rounded_md()
            .border_1()
            .border_color(rgb(0x3a3e46))
            .bg(rgb(0x23262c))
            .shadow_md()
            .text_xs()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }))
            .children(items)
            .child(div().my_1().h(px(1.)).bg(rgb(0x3a3e46)))
            .child(
                div()
                    .id("reset-columns")
                    .flex()
                    .items_center()
                    .h(px(26.))
                    .px_2()
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(|this| this.bg(rgb(0x3a3e46)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_settings(Settings { columns: Columns::default(), ..this.settings }, cx)
                    }))
                    .child("Reset columns"),
            );
        deferred(anchored().position(position).snap_to_window().child(menu))
    }

    fn render_modes(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let modes = [("default", ViewMode::Full), ("abstract", ViewMode::Overview)];
        div()
            .flex()
            .flex_none()
            .p(px(2.))
            .gap(px(2.))
            .rounded_md()
            .border_1()
            .border_color(rgb(0x3a3e46))
            .bg(rgb(BACKGROUND))
            .children(modes.map(|(label, mode)| {
                let active = self.settings.view == mode;
                div()
                    .id(label)
                    .flex()
                    .justify_center()
                    .w(px(64.))
                    .rounded_sm()
                    .cursor_pointer()
                    .when(active, |this| this.bg(rgb(0x2f4a6d)))
                    .when(!active, |this| this.text_color(rgb(0xa0a4ab)).hover(|this| this.bg(rgb(0x2a2d33))))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_settings(Settings { view: mode, ..this.settings }, cx)
                    }))
                    .child(label)
            }))
    }

    fn jump_to(&mut self, jump: Jump, cx: &mut Context<Self>) {
        self.jump = Some(jump);
        self.try_jump();
        cx.notify();
    }

    fn jump_to_newest(&mut self, cx: &mut Context<Self>) {
        self.jump = None;
        self.set_top_line(0);
        cx.notify();
    }

    fn try_jump(&mut self) {
        let finished = !matches!(self.state, LoadState::Loading);
        let Some(last) = self.shown().len().checked_sub(1) else {
            if finished {
                self.jump = None;
            }
            return;
        };
        let row = match self.jump {
            None => return,
            Some(Jump::Oldest) if finished => last,
            Some(Jump::Oldest) => return,
            Some(Jump::Commit(oid)) => match self.shown().row_of(oid) {
                Some(row) => row,
                None => {
                    if finished {
                        self.jump = None;
                    }
                    return;
                }
            },
        };
        self.jump = None;
        self.selected = Some(self.shown().oid(row));
        self.set_top_line(self.lines.line_of(row).saturating_sub(self.visible_lines / 2));
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "home" => self.jump_to_newest(cx),
            "end" => self.jump_to(Jump::Oldest, cx),
            "escape" => {
                // メニューを開いていれば、メニューだけを閉じる
                if self.menu.take().is_none() {
                    self.branch = None;
                }
                cx.notify();
            }
            _ => {}
        }
    }

    /// 読み込みの途中と失敗だけを知らせる。
    fn status(&self) -> String {
        match &self.state {
            LoadState::Loading if self.jump.is_some() => "Loading… (will jump when ready)".into(),
            LoadState::Loading => "Loading…".into(),
            LoadState::Finished => String::new(),
            LoadState::Failed(error) => format!("Failed to load: {error} (showing partial history)"),
        }
    }

    fn is_gap(&self, row: usize) -> bool {
        self.overview.skipped.get(row).is_some_and(|count| *count > 0)
    }

    /// 画面の行が属するコミットの行。省略した行は、すぐ上のコミットに属する
    fn owner(&self, line: Line) -> usize {
        let row = line.row();
        row - usize::from(self.is_gap(row))
    }

    /// 画面の行に並べる名前の、コミットと、折り返しの何番目か
    fn names_at(&self, line: Line) -> Option<(Oid, usize)> {
        match line {
            Line::Names { row, index } => Some((self.shown().oid(row), index)),
            // 省略した行には、すぐ上のコミットの最後の名前の行をまとめてある
            Line::Commit(row) if self.settings.names_row && self.is_gap(row) => {
                let oid = self.shown().oid(row - 1);
                self.name_ends.get(&oid).map(|ends| (oid, ends.len() - 1))
            }
            Line::Commit(_) => None,
        }
    }

    fn text(&mut self, oid: Oid) -> RowText {
        if let Some(text) = self.texts.get(&oid) {
            return text.clone();
        }
        let info = self.repo.as_ref().and_then(|repo| history::commit_info(repo, oid).ok());
        let text = match info {
            Some(info) => RowText {
                summary: info.summary.into(),
                author: info.author.into(),
                email: info.email.into(),
                committer: info.committer.into(),
                author_date: Some(Date::new(info.author_time)),
            },
            None => RowText {
                summary: "(unreadable commit)".into(),
                author: "".into(),
                email: "".into(),
                committer: "".into(),
                author_date: None,
            },
        };
        if self.texts.len() >= INFO_CACHE_LIMIT {
            self.texts.clear();
        }
        self.texts.insert(oid, text.clone());
        text
    }

    fn render_rows(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let gray = rgb(0xa0a4ab);
        let scale = window.scale_factor();
        let scroll = self.graph_scroll;
        // 最後に足した空の行
        let blank = range.end > self.lines.len();
        let range = range.start..range.end.min(self.lines.len());
        let blank = blank.then(|| div().h(px(ROW_HEIGHT)).into_any_element());
        if range.is_empty() {
            return blank.into_iter().collect();
        }
        let first = self.lines.at(range.start).row();
        // いちばん上の行には、コミットの行でなくても年月日を全部出す
        let top = range.start;
        let date_start = self.layout.start(Column::Date);
        let date_width = self.layout.width(Column::Date).unwrap_or_default();
        let message_start = self.layout.start(Column::Message).unwrap_or_default();
        let graph_width = self.layout.graph;
        let pinned = match self.lines.at(top) {
            _ if date_start.is_none() => None,
            Line::Commit(row) if !self.is_gap(row) => None,
            line => (0..=line.row()).rev().find(|row| !self.is_gap(*row)).map(|row| Date::new(self.shown().time(row))),
        };
        let mut date_above = pinned.clone();
        let mut author_date_above = None;
        let pin = |index: usize, line: AnyElement| match &pinned {
            Some(date) if index == top => div()
                .relative()
                .w_full()
                .h(px(ROW_HEIGHT))
                .child(line)
                .child(
                    render_day(date, [true; 3])
                        .absolute()
                        .top_0()
                        .left(px(ROW_PADDING + date_start.unwrap_or_default()))
                        .h_full()
                        .items_center()
                        .w(px(date_width))
                        .overflow_hidden()
                        .text_color(gray),
                )
                .into_any_element(),
            _ => line,
        };
        let hovered = self
            .mouse_line
            .filter(|_| window.is_window_hovered())
            .map(|line| self.top_line() + line)
            .filter(|line| *line < self.lines.len())
            .map(|line| self.owner(self.lines.at(line)));
        let highlight = self.branch.as_ref().map(|(_, highlight)| highlight);
        let graphs = graph::rows(&self.shown().chunks, first..self.lines.at(range.end - 1).row() + 1, highlight);
        range
            .map(|index| {
                let line = self.lines.at(index);
                let row = line.row();
                let graph = graphs[row - first].clone();
                let names = self.names_at(line);
                let gap = self.is_gap(row).then(|| self.overview.skipped[row]);
                let owner = self.owner(line);
                let oid = self.shown().oid(owner);
                let selected = self.selected == Some(oid);
                let opacity = if graph.dim_node { DIM_OPACITY } else { 1. };
                let base = div()
                    .id(index)
                    .flex()
                    .items_center()
                    .w_full()
                    .h(px(ROW_HEIGHT))
                    .px(px(ROW_PADDING))
                    .gap(px(ROW_GAP))
                    .whitespace_nowrap()
                    // 名前の色が埋もれないように、背景は灰色にして、左端の線で目立たせる
                    .when(selected, |this| {
                        let line = div().absolute().left_0().top_0().w(px(2.)).h_full().bg(rgb(0x4f9cf9));
                        this.bg(rgb(0x383c45)).child(line)
                    })
                    .when(!selected && hovered == Some(owner), |this| this.bg(rgb(0x2a2d33)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected = Some(oid);
                        this.jump = None;
                        cx.notify();
                    }));
                if let (Some(count), None) = (gap, names) {
                    return pin(index, base.child(render_gap(graph, count, scroll, graph_width)).into_any_element());
                }
                if let Some((_, nth)) = names {
                    let ends = &self.name_ends[&oid];
                    let start = if nth == 0 { 0 } else { ends[nth - 1] };
                    let names = self.render_names(oid, start..ends[nth], cx);
                    let graph = match gap {
                        Some(count) => render_gap(graph, count, scroll, graph_width).into_any_element(),
                        None => {
                            let lanes = graph.below();
                            canvas(
                                |_, _, _| (),
                                move |bounds, _, window, _| {
                                    paint_lines(&lanes, &graph.dim_below, scroll, bounds, window)
                                },
                            )
                            .flex_none()
                            .w(px(graph_width))
                            .h_full()
                            .into_any_element()
                        }
                    };
                    let names = base
                        .child(graph)
                        .child(
                            div()
                                .flex()
                                .flex_1()
                                .min_w_0()
                                // メッセージの左に列があれば、そのぶん空ける
                                .ml(px(message_start - graph_width - ROW_GAP))
                                .gap(px(NAME_GAP))
                                .opacity(opacity)
                                .children(names),
                        )
                        .into_any_element();
                    return pin(index, names);
                }
                // 名前に 1 行を使わないときは、メッセージの前に並べ、入りきらないぶんは数だけ出す
                let ends = self.name_ends.get(&oid).filter(|_| !self.settings.names_row);
                let shown = ends.map_or(0, |ends| ends[0]);
                let hidden = ends.map_or(0, |_| self.history.refs.labels[&oid].len() - shown);
                let names = if shown > 0 { self.render_names(oid, 0..shown, cx) } else { Vec::new() };
                let text = self.text(oid);
                let date = Date::new(self.shown().time(row));
                let mut message = Some(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(NAME_GAP))
                        .children(names)
                        .when(hidden > 0, |this| {
                            this.child(
                                div().flex_none().text_size(px(NAME_SIZE)).text_color(gray).child(format!("+{hidden}")),
                            )
                        })
                        .child(div().flex_1().min_w_0().truncate().child(text.summary)),
                );
                let columns: Vec<_> = self
                    .layout
                    .columns
                    .iter()
                    .map(|(column, width)| {
                        let cell = match column {
                            Column::Message => message.take().unwrap_or_else(div),
                            Column::Hash => {
                                let hash = oid.to_string()[..HASH_CHARS].to_owned();
                                div().font_family(fonts::MONOSPACE).child(hash)
                            }
                            Column::Author => div().truncate().child(text.author.clone()),
                            Column::Email => div().truncate().child(text.email.clone()),
                            Column::Committer => div().truncate().child(text.committer.clone()),
                            Column::AuthorDate => {
                                let date = text.author_date.as_ref();
                                date.map_or_else(div, |date| render_date(date, &mut author_date_above))
                            }
                            Column::Date => render_date(&date, &mut date_above),
                        };
                        cell.flex_none()
                            .w(px(*width))
                            .overflow_hidden()
                            .opacity(opacity)
                            .when(*column != Column::Message, |this| this.text_color(gray))
                    })
                    .collect();
                // 枠線にすると、グラフの縦の線がそこで切れる。先に描いて、グラフを上に重ねる
                let separator = div().absolute().top_0().left_0().w_full().h(px(1. / scale)).bg(rgb(0x191b1f));
                base.relative()
                    .child(separator)
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| paint_graph(&graph, false, scroll, bounds, window),
                        )
                        .flex_none()
                        .w(px(graph_width))
                        .h_full(),
                    )
                    .children(columns)
                    .into_any_element()
            })
            .chain(blank)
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
            let line = (bench.frames.len() * 7) % self.lines.len().max(1);
            self.set_top_line(line);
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
            self.state = LoadState::Failed(format!("could not write the benchmark result: {error}"));
        }
    }
}

fn name_padding(label: &Label) -> f32 {
    if label.kind == LabelKind::Tag { TAG_PADDING } else { NAME_PADDING }
}

/// 名前の前に付けるアイコン。ローカルは PC、リモートは雲、タグは荷札。ローカルとリモートをまとめた名前には両方を付ける。
fn icons(label: &Label) -> impl Iterator<Item = &'static [u8]> + use<> {
    let local = (label.kind == LabelKind::Local).then_some(&include_bytes!("../assets/local.svg")[..]);
    let remote = label.kind == LabelKind::Remote || label.remote.is_some();
    let remote = remote.then_some(&include_bytes!("../assets/remote.svg")[..]);
    let tag = (label.kind == LabelKind::Tag).then_some(&include_bytes!("../assets/tag.svg")[..]);
    local.into_iter().chain(remote).chain(tag)
}

/// 列の境目をつかんでいる間、履歴の全体に重ねる。どこへ動かしても、カーソルの形を変えずに動きを受け取る。
fn render_resize_area(cx: &mut Context<HistoryView>) -> impl IntoElement + use<> {
    let view = cx.entity();
    let events = canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            let moved = view.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    moved.update(cx, |this, cx| {
                        if event.pressed_button == Some(MouseButton::Left) {
                            this.resize_column(event.position.x, cx);
                        } else {
                            // ウィンドウの外で離した
                            this.finish_resize(cx);
                        }
                    });
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    view.update(cx, |this, cx| this.finish_resize(cx));
                }
            });
        },
    );
    deferred(div().absolute().top_0().left_0().size_full().occlude().cursor_col_resize().child(events))
}

/// 日時。すぐ上に出した `above` と同じ年月日は省き、`above` をこの日時に置き換える。
fn render_date(date: &Date, above: &mut Option<Date>) -> Div {
    let shown_parts = date.shown_parts(above.as_ref());
    *above = Some(date.clone());
    render_day(date, shown_parts).child(div().ml_2().child(date.time.clone()))
}

fn render_checkbox(checked: bool) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(14.))
        .rounded_sm()
        .border_1()
        .border_color(rgb(0x5a5f69))
        .when(checked, |this| this.bg(rgb(0x2f6f9f)).text_color(rgb(0xffffff)).child("✓"))
}

/// 年月日。省く位も幅は残し、縦に揃える。
fn render_day(date: &Date, shown_parts: [bool; 3]) -> Div {
    let parts = date.day_parts.iter().zip(shown_parts);
    div()
        .flex()
        .font_family(fonts::MONOSPACE)
        .children(parts.map(|(part, shown)| div().when(!shown, |this| this.invisible()).child(part.clone())))
}

/// 省いたコミットをまとめた行のグラフ。縦の 3 点と、その横に数だけを出す。枝が見えないところにあれば、数も出さない。
fn render_gap(graph: RowGraph, count: u32, scroll: f32, width: f32) -> impl IntoElement {
    let color = lane_color(graph.node, graph.dim_node);
    let center = lane_center(graph.node, scroll, width);
    let label = count.to_string();
    let label_width = 8. * label.len() as f32 + 6.;
    div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .w(px(width))
        .h_full()
        .child(
            canvas(|_, _, _| (), move |bounds, _, window, _| paint_graph(&graph, true, scroll, bounds, window))
                .absolute()
                .size_full(),
        )
        .children(center.map(|center| {
            // 全体の背景と同じ色なので、線に重なったところだけ、線が薄く透けて見える
            div()
                .absolute()
                .map(|this| {
                    // 右に置くと名前に重なるなら、線の左に置く
                    if center + 3. + label_width > width + ROW_GAP {
                        this.right(px(width - center + 3.))
                    } else {
                        this.left(px(center + 3.))
                    }
                })
                .px(px(3.))
                .rounded_full()
                .bg(rgba(0x1e2025c8))
                .text_xs()
                .line_height(px(14.))
                .whitespace_nowrap()
                .text_color(color)
                .child(label)
        }))
}

impl Render for HistoryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.fit_columns(window, cx);
        self.bench_step(window);
        self.visible_lines = ((f32::from(window.viewport_size().height) - TOOLBAR_HEIGHT - ROW_HEIGHT - FOOTER_HEIGHT)
            / ROW_HEIGHT) as usize;
        self.set_top_line(self.top_line());
        self.measure_graph();
        // 最後の行の下にも余りを空けられるように、空の行を 1 つ足す
        let count = if self.lines.len() == 0 { 0 } else { self.lines.len() + 1 };
        let list =
            uniform_list("history", count, cx.processor(Self::render_rows)).track_scroll(&self.scroll).size_full();
        let view = cx.entity();
        let (scrolled, moved) = (view.clone(), view.clone());
        // 一覧が 1px 単位で動かす前に受け取り、行の単位で動かす。
        // マウスの位置もここで受け取る。行ごとのホバーでは、コミットの行をまとめて光らせられない
        let scroll_area = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                window.on_mouse_event(move |event: &ScrollEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && bounds.contains(&event.position) {
                        cx.stop_propagation();
                        scrolled.update(cx, |this, cx| {
                            // メニューの下にある一覧を動かさない
                            if this.menu.is_none() {
                                this.on_scroll(event.delta, cx);
                            }
                        });
                    }
                });
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let line = bounds
                            .contains(&event.position)
                            .then(|| ((event.position.y - bounds.top()) / px(ROW_HEIGHT)) as usize);
                        moved.update(cx, |this, cx| {
                            let line = line
                                .filter(|_| this.bar_drag.is_none() && this.menu.is_none() && this.resize.is_none());
                            this.set_mouse_line(line, cx)
                        });
                    }
                });
                window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        view.update(cx, |this, cx| this.set_mouse_line(None, cx));
                    }
                });
            },
        );
        div()
            .relative()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(BACKGROUND))
            .text_color(rgb(0xe3e5e8))
            .text_sm()
            .child(self.render_header(cx).on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.menu = Some(event.position);
                    cx.notify();
                }),
            ))
            .children(self.resize.as_ref().map(|_| render_resize_area(cx)))
            .children(self.menu.map(|position| self.render_menu(position, cx)))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(list)
                    .child(scroll_area.absolute().top_0().left_0().size_full())
                    // 出たり消えたりしても行が上下に動かないように、一覧の上に重ねる
                    .children(self.render_bar(Axis::Horizontal, cx))
                    .children(self.render_bar(Axis::Vertical, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .h(px(FOOTER_HEIGHT))
                    .bg(rgb(0x17191d))
                    .text_xs()
                    .child(div().flex_1().min_w_0().truncate().child(self.status()))
                    .child(self.render_names_row(cx))
                    .child(self.render_modes(cx)),
            )
    }
}
