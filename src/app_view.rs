//! ウィンドウ全体。左にリポジトリとブランチ、右に選択中のリポジトリの履歴を置く。

use std::{
    ops::Range,
    path::{Path, PathBuf},
    time::Instant,
};

use gpui::{
    ClickEvent, Context, Div, DragMoveEvent, Entity, SharedString, Stateful, Subscription, Window, div, prelude::*, px,
    rgb, uniform_list,
};

use crate::{
    add_view::{AddEvent, AddView},
    fonts,
    history_view::{BRANCH_COLOR, HistoryView, SettingsChanged},
    repo_list::RepoList,
    settings::Settings,
    workspace::{Workspaces, folder_name},
};

pub const SIDEBAR_WIDTH: f32 = 230.;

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
        if let Some(path) = self.repos.active_path() {
            let (path, started, bench) = (path.to_owned(), self.started, self.bench.take());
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

    fn render_branches(&mut self, range: Range<usize>, _: &mut Window, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let Some((history, _)) = &self.history else { return Vec::new() };
        let (branches, active) = (history.read(cx).branches(), history.read(cx).branch());
        range
            .filter_map(|index| Some((index, branches.get(index)?)))
            .map(|(index, branch)| {
                let (oid, name, history) = (branch.oid, branch.name.clone(), history.clone());
                let active = active == Some(&*branch.name);
                div()
                    .id(index)
                    .flex()
                    .items_center()
                    .gap_1()
                    .w_full()
                    .h(px(24.))
                    .px_2()
                    .hover(|this| this.bg(rgb(0x2a2d33)))
                    .cursor_pointer()
                    .when(active, |this| this.bg(rgb(0x2a2d33)).text_color(rgb(BRANCH_COLOR)))
                    .on_click(move |_, _, cx| {
                        history.update(cx, |history, cx| {
                            if history.toggle_branch(&name, cx) {
                                history.show_commit(oid, cx);
                            }
                        })
                    })
                    .child(
                        div()
                            .flex_none()
                            .w(px(12.))
                            .text_color(rgb(0x7bc77e))
                            .when(branch.current, |this| this.child("●")),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(branch.name.clone()))
            })
            .collect()
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let header = |label: &'static str| {
            div().flex().flex_none().items_center().justify_between().px_2().h(px(32.)).text_xs().child(label)
        };
        let repos: Vec<_> =
            self.repos.paths.iter().enumerate().map(|(index, path)| self.render_repo(index, path, cx)).collect();
        let branch_count = self.history.as_ref().map_or(0, |(history, _)| history.read(cx).branches().len());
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
                header("Repositories").child(
                    div()
                        .id("add")
                        .px_2()
                        .rounded_sm()
                        .bg(rgb(0x2f3239))
                        .hover(|this| this.bg(rgb(0x3a3e46)))
                        .cursor_pointer()
                        .on_click(cx.listener(Self::open_add_view))
                        .child("＋ Add"),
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
            .child(header("Branch").border_t_1().border_color(rgb(0x2f3239)))
            .child(uniform_list("branches", branch_count, cx.processor(Self::render_branches)).flex_1().min_h_0())
    }
}

impl Render for AppView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match (&self.adding, &self.history) {
            (Some((adding, _)), _) => adding.clone().into_any_element(),
            (None, Some((history, _))) => history.clone().into_any_element(),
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
