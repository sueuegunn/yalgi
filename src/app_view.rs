//! ウィンドウ全体。左にリポジトリとブランチ、右に選択中のリポジトリの履歴を置く。

use std::{
    ops::Range,
    path::{Path, PathBuf},
    time::Instant,
};

use gpui::{
    ClickEvent, Context, Div, Entity, SharedString, Stateful, Subscription, Window, div, prelude::*, px, rgb,
    uniform_list,
};

use crate::{
    add_view::{AddEvent, AddView},
    history_view::{BRANCH_COLOR, HistoryView, SettingsChanged},
    repo_list::RepoList,
    settings::Settings,
    workspace::{Workspaces, folder_name},
};

pub const SIDEBAR_WIDTH: f32 = 230.;

pub struct AppView {
    repos: RepoList,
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
            Some(path) => this.add(&path, window, cx),
            None => this.open_active(window, cx),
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

    fn add(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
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
        self.open_active(window, cx);
    }

    fn save(&mut self) {
        if let Some(file) = &self.file
            && let Err(error) = self.repos.save(file)
        {
            self.error = Some(format!("Could not save the repository list: {error}").into());
        }
    }

    fn open_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 新しい履歴を読み始める前に、前の履歴を手放す
        self.history = None;
        let title = match self.repos.active_path() {
            Some(path) => {
                let (path, started, bench) = (path.to_owned(), self.started, self.bench.take());
                let title = format!("{} - yalgi", folder_name(&path));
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
                title
            }
            None => "yalgi".into(),
        };
        window.set_window_title(&title);
        cx.notify();
    }

    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.adding = None;
        if self.repos.active == Some(index) {
            return cx.notify();
        }
        self.error = None;
        self.repos.active = Some(index);
        self.save();
        self.open_active(window, cx);
    }

    fn remove(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let was_active = self.repos.active == Some(index);
        self.error = None;
        self.repos.remove(index);
        self.save();
        if let Some((adding, _)) = &self.adding {
            adding.update(cx, |adding, cx| adding.set_added(self.repos.paths.clone(), cx));
        }
        if was_active {
            self.open_active(window, cx);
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
        let subscription = cx.subscribe_in(&view, window, |this, _, event, window, cx| match event {
            AddEvent::Picked(path) => this.add(path, window, cx),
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
        div()
            .id(("repo", index))
            .group("repo")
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
            .on_click(cx.listener(move |this, _, window, cx| this.select(index, window, cx)))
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
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.remove(index, window, cx);
                    }))
                    .child("×"),
            )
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
            .child(div().id("repos").flex().flex_col().flex_1().min_h_0().overflow_y_scroll().children(repos))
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
            .text_sm()
            .child(self.render_sidebar(cx))
            .child(div().flex_1().min_w_0().h_full().child(content))
    }
}
