//! ウィンドウ全体。左にリポジトリとブランチ、右に選択中のリポジトリの履歴を置く。

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, ClickEvent, Context, DispatchPhase, Div, DragMoveEvent, Entity,
    MouseDownEvent, ScrollEvent, SharedString, Stateful, Subscription, Svg, UniformListScrollHandle, Window, canvas,
    div, ease_out_quint, prelude::*, px, rgb, svg, uniform_list,
};

use crate::{
    add_view::{AddEvent, AddView},
    branch_tree::{self, Group, Kind, Row},
    fonts,
    history::Branch,
    history_view::{BRANCH_COLOR, HistoryView, SettingsChanged},
    remote_tags::RemoteTags,
    repo_list::RepoList,
    scrollbar::Wheel,
    settings::Settings,
    text_field::{FieldEvent, TextField},
    toolbar::{Finished, TOOLBAR_HEIGHT, Toolbar, button, button_icon},
    workspace::{Workspaces, folder_name},
};

pub const SIDEBAR_WIDTH: f32 = 230.;
const BRANCH_HEIGHT: f32 = 24.;
/// 検索の欄に入れられる文字数
const SEARCH_CHARS: usize = 100;
/// 広げた検索の欄の幅。右端のアイコンも含む
const SEARCH_WIDTH: f32 = 118.;
const SEARCH_ICON: f32 = 22.;
/// 虫眼鏡の絵の右端を、下に並ぶブランチの数の右端に揃えるため、アイコンの余白のぶん右へずらす
const SEARCH_SHIFT: f32 = 6.;
/// フォルダの中を、右へずらす幅
const BRANCH_INDENT: f32 = 12.;

/// ドラッグしているリポジトリ。マウスに付いて動く見た目も兼ねる
#[derive(Clone)]
struct DraggedRepo {
    index: usize,
    name: SharedString,
}

impl Render for DraggedRepo {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // ウィンドウの中身とは別に描かれるので、文字の設定を引き継がない
        div()
            .font(fonts::ui())
            .text_sm()
            .text_color(rgb(0xe3e5e8))
            .w(px(SIDEBAR_WIDTH))
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(rgb(0x3a3e46))
            .opacity(0.85)
            .child(div().truncate().child(self.name.clone()))
    }
}

/// ブランチの検索
struct BranchSearch {
    field: Entity<TextField>,
    /// 検索の結果の中で、開け閉めを変えたフォルダ
    toggled: HashSet<Group>,
    /// 検索を始める前の `branch_top`
    top_before: usize,
    _subscription: Subscription,
}

pub struct AppView {
    repos: RepoList,
    /// ドラッグ中のリポジトリを離したら入る、すき間の番号。離しても並びが変わらないなら `None`
    drop_gap: Option<usize>,
    /// 一覧の保存先。`None` なら保存しない
    file: Option<PathBuf>,
    workspaces: Entity<Workspaces>,
    /// ワークスペースの保存先。`None` なら保存しない
    workspaces_file: Option<PathBuf>,
    /// リポジトリを追加する画面。開いている間は履歴の代わりに表示する
    adding: Option<(Entity<AddView>, Subscription)>,
    /// 開いている履歴は 1 つだけ。タブを増やしてもメモリが増えないように、切り替えたら捨てる
    history: Option<(Entity<HistoryView>, [Subscription; 2])>,
    /// 開いているリポジトリを操作するボタン
    toolbar: Option<(Entity<Toolbar>, Subscription)>,
    /// 一覧に出しているブランチとタグ
    branches: Arc<[Branch]>,
    remote_tags: Arc<RemoteTags>,
    /// ブランチの一覧の行。`None` なら作り直す
    branch_rows: Option<Vec<Row>>,
    /// 上へ隠れたぶんの行数
    branch_top: usize,
    branch_wheel: Wheel,
    /// 高さを知るためだけに使う。スクロールの位置は `branch_top` で決める
    branch_list: UniformListScrollHandle,
    /// リポジトリごとの、初めの状態から開け閉めを変えたフォルダ
    toggled: HashMap<PathBuf, HashSet<Group>>,
    /// 検索の欄を閉じている間は `None`
    search: Option<BranchSearch>,
    settings: Settings,
    /// 設定の保存先。`None` なら保存しない
    settings_file: Option<PathBuf>,
    error: Option<SharedString>,
    started: Instant,
    bench: Option<PathBuf>,
}

impl AppView {
    pub fn new(
        config: Option<PathBuf>,
        path: Option<PathBuf>,
        started: Instant,
        bench: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            repos: RepoList::default(),
            drop_gap: None,
            file: config.as_ref().map(|dir| dir.join("repositories.txt")),
            workspaces: cx.new(|_| Workspaces::default()),
            workspaces_file: config.as_ref().map(|dir| dir.join("workspaces.txt")),
            settings: Settings::default(),
            settings_file: config.map(|dir| dir.join("settings.txt")),
            adding: None,
            history: None,
            toolbar: None,
            branches: Arc::default(),
            remote_tags: Arc::default(),
            branch_rows: None,
            branch_top: 0,
            branch_wheel: Wheel::default(),
            branch_list: UniformListScrollHandle::new(),
            toggled: HashMap::new(),
            search: None,
            error: None,
            started,
            bench,
        };
        if let Some(file) = &this.file {
            match RepoList::load(file) {
                Ok(repos) => this.repos = repos,
                Err(error) => {
                    // 読めなかった一覧を、空の一覧で上書きしない
                    this.error = Some(format!("Could not load the repository list: {error}").into());
                    this.file = None;
                }
            }
        }
        if let Some(file) = &this.workspaces_file {
            match Workspaces::load(file) {
                Ok(workspaces) => this.workspaces = cx.new(|_| workspaces),
                Err(error) => {
                    this.error = Some(format!("Could not load workspaces: {error}").into());
                    this.workspaces_file = None;
                }
            }
        }
        if let Some(file) = &this.settings_file {
            match Settings::load(file) {
                Ok(settings) => this.settings = settings,
                Err(error) => {
                    this.error = Some(format!("Could not load settings: {error}").into());
                    this.settings_file = None;
                }
            }
        }
        cx.observe(&this.workspaces, |this, workspaces, cx| {
            if let Some(file) = &this.workspaces_file
                && let Err(error) = workspaces.read(cx).save(file)
            {
                this.error = Some(format!("Could not save workspaces: {error}").into());
            }
            cx.notify();
        })
        .detach();
        match path {
            Some(path) => this.add(&path, cx),
            None => this.open_active(cx),
        }
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active()
                && let Some((history, _)) = &this.history
            {
                history.update(cx, |history, cx| history.refresh(cx));
                if let Some((toolbar, _)) = &this.toolbar {
                    toolbar.update(cx, |toolbar, cx| toolbar.refresh(cx));
                }
            }
        })
        .detach();
        this
    }

    fn add(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.error = None;
        match self.repos.add(path) {
            Ok(()) => {
                self.adding = None;
                self.save();
            }
            Err(_) => {
                self.error = Some(format!("Not a Git repository: {}", path.display()).into());
                if self.history.is_some() {
                    return cx.notify();
                }
            }
        }
        self.open_active(cx);
    }

    fn save(&mut self) {
        if let Some(file) = &self.file
            && let Err(error) = self.repos.save(file)
        {
            self.error = Some(format!("Could not save the repository list: {error}").into());
        }
    }

    fn open_active(&mut self, cx: &mut Context<Self>) {
        // 新しい履歴を読み始める前に、前の履歴を手放す
        self.history = None;
        self.toolbar = None;
        self.branch_rows = None;
        self.branch_top = 0;
        self.search = None;
        if let Some(path) = self.repos.active_path() {
            let (path, started, bench) = (path.to_owned(), self.started, self.bench.take());
            let toolbar = cx.new(|cx| Toolbar::new(path.clone(), cx));
            let finished = cx.subscribe(&toolbar, |this, _, _: &Finished, cx| {
                if let Some((history, _)) = &this.history {
                    history.update(cx, |history, cx| history.refresh(cx));
                }
            });
            self.toolbar = Some((toolbar, finished));
            let history = cx.new(|cx| HistoryView::new(path, self.settings, started, bench, cx));
            let changed = cx.observe(&history, |_, _, cx| cx.notify());
            let settings = cx.subscribe(&history, |this, _, SettingsChanged(settings), cx| {
                this.settings = *settings;
                if let Some(file) = &this.settings_file
                    && let Err(error) = this.settings.save(file)
                {
                    this.error = Some(format!("Could not save settings: {error}").into());
                }
                cx.notify();
            });
            self.history = Some((history, [changed, settings]));
        }
        cx.notify();
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.adding = None;
        if self.repos.active == Some(index) {
            return cx.notify();
        }
        self.error = None;
        self.repos.active = Some(index);
        self.save();
        self.open_active(cx);
    }

    fn set_drop_gap(&mut self, from: usize, gap: usize, cx: &mut Context<Self>) {
        self.drop_gap = (gap != from && gap != from + 1).then_some(gap);
        cx.notify();
    }

    fn drop_repo(&mut self, dragged: &DraggedRepo, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(gap) = self.drop_gap.take() {
            self.error = None;
            self.repos.move_to(dragged.index, gap);
            self.save();
        }
        cx.notify();
    }

    fn remove(&mut self, index: usize, cx: &mut Context<Self>) {
        let was_active = self.repos.active == Some(index);
        self.error = None;
        self.repos.remove(index);
        self.save();
        if let Some((adding, _)) = &self.adding {
            adding.update(cx, |adding, cx| adding.set_added(self.repos.paths.clone(), cx));
        }
        if was_active {
            self.open_active(cx);
        }
        cx.notify();
    }

    fn open_add_view(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.adding.is_some() {
            return;
        }
        self.error = None;
        let workspaces = self.workspaces.read(cx);
        // 選択中のリポジトリの仲間を足すことが多いので、同じワークスペースから始める
        let selected = self
            .repos
            .active_path()
            .and_then(|path| workspaces.containing(path))
            .or((!workspaces.items.is_empty()).then_some(0));
        let (workspaces, added) = (self.workspaces.clone(), self.repos.paths.clone());
        let view = cx.new(|cx| AddView::new(workspaces, selected, added, window, cx));
        let subscription = cx.subscribe_in(&view, window, |this, _, event, _, cx| match event {
            AddEvent::Picked(path) => this.add(path, cx),
            AddEvent::Closed => {
                this.adding = None;
                cx.notify();
            }
        });
        let focus = view.read(cx).focus.clone();
        focus.focus(window, cx);
        self.adding = Some((view, subscription));
        cx.notify();
    }

    fn render_repo(&self, index: usize, path: &Path, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let active = self.repos.active == Some(index);
        let workspaces = self.workspaces.read(cx);
        let workspace = workspaces.containing(path).map(|index| workspaces.items[index].name());
        let gap = self.drop_gap.filter(|_| cx.has_active_drag());
        let last = index + 1 == self.repos.paths.len();
        let line = || div().absolute().left_0().w_full().h(px(2.)).bg(rgb(0x4f9cf9));
        let dragged = DraggedRepo { index, name: folder_name(path).into() };
        div()
            .id(("repo", index))
            .group("repo")
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .pl_2()
            .pr_1()
            .py_1()
            .border_l_2()
            .border_color(if active { rgb(0x4f9cf9) } else { rgb(0x17191d) })
            .when(active, |this| this.bg(rgb(0x2a2d33)))
            .hover(|this| this.bg(rgb(0x2a2d33)))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.select(index, cx)))
            .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
            .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<DraggedRepo>, _, cx| {
                if event.bounds.contains(&event.event.position) {
                    // 行の上半分なら前、下半分なら後ろに入れる
                    let after = event.event.position.y > event.bounds.center().y;
                    this.set_drop_gap(event.drag(cx).index, index + usize::from(after), cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .children(workspace.map(|name| {
                        let gray = rgb(0xa0a4ab);
                        div()
                            .flex()
                            .flex_none()
                            .gap_1()
                            .text_color(gray)
                            .child(div().max_w(px(90.)).truncate().child(name))
                            .child("/")
                    }))
                    .child(div().flex_1().min_w_0().truncate().child(folder_name(path))),
            )
            .child(
                // 一覧から外すだけで、フォルダには触らない
                div()
                    .id(("remove", index))
                    .flex_none()
                    .px_1()
                    .rounded_sm()
                    .invisible()
                    .group_hover("repo", |this| this.visible())
                    .hover(|this| this.bg(rgb(0x444954)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.remove(index, cx);
                    }))
                    .child("×"),
            )
            .when(gap == Some(index), |this| this.child(line().top_0()))
            .when(last && gap == Some(index + 1), |this| this.child(line().bottom_0()))
    }

    /// ブランチか、フォルダの開け閉めが変わっていたら、一覧を作り直す。
    fn update_branches(&mut self, cx: &Context<Self>) {
        let (branches, remote_tags) = match &self.history {
            Some((history, _)) => {
                let history = history.read(cx);
                (history.branches().clone(), history.remote_tags().clone())
            }
            None => Default::default(),
        };
        let same = Arc::ptr_eq(&branches, &self.branches) && Arc::ptr_eq(&remote_tags, &self.remote_tags);
        if self.branch_rows.is_none() || !same {
            let toggled = self.repos.active_path().and_then(|path| self.toggled.get(path));
            let rows = match &self.search {
                Some(search) if !self.query(cx).is_empty() => {
                    branch_tree::rows(&branches, &remote_tags, self.query(cx), &search.toggled)
                }
                _ => branch_tree::rows(&branches, &remote_tags, "", toggled.unwrap_or(&HashSet::new())),
            };
            self.branch_rows = Some(rows);
            self.branches = branches;
            self.remote_tags = remote_tags;
        }
    }

    /// ブランチの検索に使う語。検索していなければ空
    fn query<'a>(&self, cx: &'a App) -> &'a str {
        self.search.as_ref().map_or("", |search| search.field.read(cx).text().trim())
    }

    /// 検索の欄を開く。もう開いていれば閉じて、元の一覧に戻す。
    fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.branch_rows = None;
        cx.notify();
        if let Some(search) = self.search.take() {
            self.branch_top = search.top_before;
            // 右の画面のキー操作が、すぐ使えるようにする
            if search.field.read(cx).focus.is_focused(window) {
                let focus = match (&self.adding, &self.history) {
                    (Some((adding, _)), _) => adding.read(cx).focus.clone(),
                    (None, Some((history, _))) => history.read(cx).focus.clone(),
                    (None, None) => return,
                };
                focus.focus(window, cx);
            }
            return;
        }
        let field = cx.new(|cx| {
            let mut field = TextField::new("Search", SEARCH_CHARS, cx);
            field.right_padding = SEARCH_ICON + 4.;
            field
        });
        let subscription = cx.subscribe_in(&field, window, |this, _, event, window, cx| match event {
            FieldEvent::Changed => this.update_search(cx),
            FieldEvent::Submitted => {}
            FieldEvent::Cancelled => this.toggle_search(window, cx),
        });
        field.read(cx).focus.clone().focus(window, cx);
        let top_before = self.branch_top;
        self.search = Some(BranchSearch { field, toggled: HashSet::new(), top_before, _subscription: subscription });
    }

    /// `top` は、開け閉めしたあとの `branch_top`
    fn toggle_group(&mut self, group: &Group, top: usize, cx: &mut Context<Self>) {
        let searching = !self.query(cx).is_empty();
        let toggled = match &mut self.search {
            Some(search) if searching => &mut search.toggled,
            _ => {
                let Some(path) = self.repos.active_path() else { return };
                self.toggled.entry(path.to_owned()).or_default()
            }
        };
        if !toggled.remove(group) {
            toggled.insert(group.clone());
        }
        self.branch_rows = None;
        self.branch_top = top;
        cx.notify();
    }

    fn render_branches(&mut self, range: Range<usize>, _: &mut Window, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let (Some((history, _)), Some(rows)) = (&self.history, &self.branch_rows) else { return Vec::new() };
        // 行の上端が、いつも一覧の上端に揃うようにする。最後の行まで来たら、余った高さは下に空ける
        let height = self.branch_list.0.borrow().base_handle.bounds().size.height;
        let lines = (height / px(BRANCH_HEIGHT)) as usize;
        self.branch_top = self.branch_top.min(rows.len().saturating_sub(lines));
        let top = self.branch_top;
        let visible = branch_tree::visible(rows, top, range.end);
        let stacked = (0..visible.len()).take_while(|line| visible[*line] != top + line).count();
        let selected = history.read(cx).branch();
        let selected = selected.and_then(|name| self.branches.iter().find(|branch| branch.ref_name() == *name));
        let current = self.branches.iter().find(|branch| branch.current);
        let yellow = rgb(BRANCH_COLOR);
        range
            .filter_map(|line| Some((line, *visible.get(line)?)))
            .map(|(line, index)| {
                let row = &rows[index];
                // 積み重なったフォルダを押しても、その行の位置は動かさない
                let new_top = index - line;
                let line = div()
                    .id(line)
                    .flex()
                    .items_center()
                    .gap_1()
                    .w_full()
                    .h(px(BRANCH_HEIGHT))
                    .pl(px(8. + BRANCH_INDENT * row.depth as f32))
                    .pr_2()
                    .when(line < stacked, |this| this.bg(rgb(0x23262c)))
                    .when(line + 1 == stacked, |this| this.border_b_1().border_color(rgb(0x3a3e46)))
                    .hover(|this| this.bg(rgb(0x2a2d33)))
                    .cursor_pointer();
                let label = div().flex_1().min_w_0().truncate();
                let dot = || div().flex_none().w(px(12.)).text_color(rgb(0x7bc77e));
                match &row.kind {
                    Kind::Group { group, count, open } => {
                        // 閉じたフォルダに隠れているブランチがわかるようにする
                        let hides = |branch: Option<&Branch>| {
                            !open && branch.is_some_and(|it| group.contains(it, &self.remote_tags))
                        };
                        let toggled = group.clone();
                        line.when(hides(selected), |this| this.text_color(yellow))
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle_group(&toggled, new_top, cx)))
                            .child(chevron(*open))
                            .when(group.path.is_empty(), |this| this.child(group_icon(group)))
                            // `/` でつながった長い名前は、終わりのほうが見分けに要る
                            .child(label.text_ellipsis_start().child(row.label.clone()))
                            .when(hides(current), |this| this.child(dot().child("●")))
                            .child(div().flex_none().text_xs().text_color(rgb(0xa0a4ab)).child(count.to_string()))
                    }
                    // 指しているコミットが手元にないので、押しても何もしない
                    Kind::RemoteTag => line
                        .cursor_default()
                        .text_color(rgb(0xa0a4ab))
                        .child(dot())
                        .child(label.child(row.label.clone())),
                    Kind::Branch(branch) => {
                        let branch = &self.branches[*branch];
                        let (oid, name) = (branch.oid, branch.ref_name());
                        let active = selected.is_some_and(|it| it.name == branch.name && it.kind == branch.kind);
                        let history = history.clone();
                        line.when(active, |this| this.bg(rgb(0x2a2d33)).text_color(yellow))
                            .on_click(move |_, _, cx| {
                                history.update(cx, |history, cx| {
                                    if history.toggle_branch(name.clone(), cx) {
                                        history.show_commit(oid, cx);
                                    }
                                })
                            })
                            .child(dot().when(branch.current, |this| this.child("●")))
                            .child(label.child(row.label.clone()))
                    }
                }
            })
            .collect()
    }

    /// 検索の語が変わったので、一覧を先頭から出し直す。
    fn update_search(&mut self, cx: &mut Context<Self>) {
        self.branch_rows = None;
        self.branch_top = 0;
        if let Some(search) = &mut self.search {
            search.toggled.clear();
        }
        cx.notify();
    }

    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(search) = &self.search else { return };
        search.field.update(cx, |field, cx| {
            field.set_text(String::new(), cx);
            field.focus.focus(window, cx);
        });
        self.update_search(cx);
    }

    /// 虫眼鏡のアイコン。押すと、アイコンの位置はそのままで、左へ検索の欄が広がる。
    /// 何か入力してある間は、入力を消すバツ印に変わる。
    fn render_search(&self, cx: &mut Context<Self>) -> AnyElement {
        let clears = self.search.as_ref().is_some_and(|search| !search.field.read(cx).is_empty());
        let image = if clears {
            &include_bytes!("../assets/clear.svg")[..]
        } else {
            &include_bytes!("../assets/search.svg")[..]
        };
        let icon =
            div()
                .id("search")
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(SEARCH_ICON))
                .rounded_sm()
                .hover(|this| this.bg(rgb(0x3a3e46)))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    if clears { this.clear_search(window, cx) } else { this.toggle_search(window, cx) }
                }))
                .child(svg().data(image).size(px(14.)).text_color(rgb(0xe3e5e8)));
        let Some(search) = &self.search else { return icon.mr(px(1. - SEARCH_SHIFT)).into_any_element() };
        div()
            .relative()
            .flex_none()
            .mr(px(-SEARCH_SHIFT))
            .text_xs()
            .child(search.field.clone())
            .child(icon.absolute().top(px(1.)).right(px(1.)))
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                // 見つけたブランチを続けて選べるように、一覧の中を押しても閉じない
                let list = this.branch_list.0.borrow().base_handle.bounds();
                if !list.contains(&event.position) {
                    this.toggle_search(window, cx);
                }
            }))
            .with_animation(
                "search-field",
                Animation::new(Duration::from_millis(120)).with_easing(ease_out_quint()),
                |this, progress| this.w(px(SEARCH_ICON + (SEARCH_WIDTH - SEARCH_ICON) * progress)),
            )
            .into_any_element()
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let header = |label: &'static str| {
            div().flex().flex_none().items_center().justify_between().px_2().h(px(TOOLBAR_HEIGHT)).child(label)
        };
        let repos: Vec<_> =
            self.repos.paths.iter().enumerate().map(|(index, path)| self.render_repo(index, path, cx)).collect();
        let count = self.branch_rows.as_ref().map_or(0, Vec::len);
        let list = uniform_list("branches", count, cx.processor(Self::render_branches)).track_scroll(&self.branch_list);
        let view = cx.entity();
        let wheel_area = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                window.on_mouse_event(move |event: &ScrollEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && bounds.contains(&event.position) {
                        cx.stop_propagation();
                        view.update(cx, |this, cx| {
                            this.branch_top = this.branch_wheel.scroll(this.branch_top, event.delta, BRANCH_HEIGHT);
                            cx.notify();
                        });
                    }
                });
            },
        );
        let branches = div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(list.size_full())
            .when(count == 0 && !self.query(cx).is_empty(), |this| {
                let note = div().absolute().top_0().left_0().px_2().text_xs().text_color(rgb(0xa0a4ab));
                this.child(note.child("No matching branches or tags"))
            })
            .child(wheel_area.absolute().top_0().left_0().size_full());
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .bg(rgb(0x17191d))
            .border_r_1()
            .border_color(rgb(0x2f3239))
            .child(
                header("Repositories").border_b_1().border_color(rgb(0x2f3239)).child(
                    button("add")
                        .hover(|this| this.bg(rgb(0x3a3e46)))
                        .cursor_pointer()
                        .on_click(cx.listener(Self::open_add_view))
                        .child(button_icon(include_bytes!("../assets/plus.svg")).text_color(rgb(0xe3e5e8)))
                        .child("Add"),
                ),
            )
            .children(
                self.error.clone().map(|error| div().px_2().pb_1().text_xs().text_color(rgb(0xf2777a)).child(error)),
            )
            .child(
                div()
                    .id("repos")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    // 行より先に呼ばれる。行の上なら、このあと行が決め直す
                    .on_drag_move(cx.listener(|this, event: &DragMoveEvent<DraggedRepo>, _, cx| {
                        let from = event.drag(cx).index;
                        // 一覧の下の空いたところなら末尾へ。一覧の外なら動かさない
                        let inside = event.bounds.contains(&event.event.position);
                        this.set_drop_gap(from, if inside { this.repos.paths.len() } else { from }, cx);
                    }))
                    .on_drop(cx.listener(Self::drop_repo))
                    .children(repos),
            )
            .child(header("Branch / Tag").border_t_1().border_color(rgb(0x2f3239)).child(self.render_search(cx)))
            .child(branches)
    }
}

fn chevron(open: bool) -> Svg {
    let data = if open {
        &include_bytes!("../assets/chevron-down.svg")[..]
    } else {
        &include_bytes!("../assets/chevron-right.svg")[..]
    };
    svg().flex_none().data(data).size(px(12.)).text_color(rgb(0xa0a4ab))
}

/// 見出しのアイコン。履歴の中の名前と同じ絵にする
fn group_icon(group: &Group) -> Svg {
    let (data, color) = if group.tag {
        (&include_bytes!("../assets/tag.svg")[..], 0xe3e5e8)
    } else if group.remote {
        (&include_bytes!("../assets/remote.svg")[..], 0x6aa9ee)
    } else {
        (&include_bytes!("../assets/local.svg")[..], 0xd0a040)
    };
    svg().flex_none().data(data).size(px(14.)).text_color(rgb(color))
}

impl Render for AppView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_branches(cx);
        let content = match (&self.adding, &self.history) {
            (Some((adding, _)), _) => adding.clone().into_any_element(),
            (None, Some((history, _))) => div()
                .flex()
                .flex_col()
                .size_full()
                .children(self.toolbar.as_ref().map(|(toolbar, _)| toolbar.clone()))
                .child(div().flex_1().min_h_0().child(history.clone()))
                .into_any_element(),
            (None, None) => div()
                .flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_color(rgb(0xa0a4ab))
                .child("Click “＋ Add” at the top left to add a repository")
                .into_any_element(),
        };
        div()
            .flex()
            .size_full()
            .bg(rgb(0x1e2025))
            .text_color(rgb(0xe3e5e8))
            .font(fonts::ui())
            .text_sm()
            .child(self.render_sidebar(cx))
            .child(div().flex_1().min_w_0().h_full().child(content))
    }
}
