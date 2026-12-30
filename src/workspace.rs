//! ウィンドウ全体。左にリポジトリとブランチ、右に選択中のリポジトリの履歴を置く。

use std::{
    ops::Range,
    path::{Path, PathBuf},
    time::Instant,
};

use gpui::{
    ClickEvent, Context, Div, Entity, PathPromptOptions, SharedString, Stateful, Subscription, Window, div, prelude::*,
    px, rgb, uniform_list,
};

use crate::{history_view::HistoryView, repo_list::RepoList};

const SIDEBAR_WIDTH: f32 = 230.;

pub struct Workspace {
    repos: RepoList,
    /// 一覧の保存先。`None` なら保存しない
    file: Option<PathBuf>,
    /// 開いている履歴は 1 つだけ。タブを増やしてもメモリが増えないように、切り替えたら捨てる
    history: Option<(Entity<HistoryView>, Subscription)>,
    error: Option<SharedString>,
    started: Instant,
    bench: Option<PathBuf>,
}

impl Workspace {
    pub fn new(
        file: Option<PathBuf>,
        path: Option<PathBuf>,
        started: Instant,
        bench: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self { repos: RepoList::default(), file, history: None, error: None, started, bench };
        if let Some(file) = &this.file {
            match RepoList::load(file) {
                Ok(repos) => this.repos = repos,
                Err(error) => {
                    // 読めなかった一覧を、空の一覧で上書きしない
                    this.error = Some(format!("一覧を読めませんでした: {error}").into());
                    this.file = None;
                }
            }
        }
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
            Ok(()) => self.save(),
            Err(_) => {
                self.error = Some(format!("Git リポジトリではありません: {}", path.display()).into());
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
            self.error = Some(format!("一覧を保存できませんでした: {error}").into());
        }
    }

    fn open_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 新しい履歴を読み始める前に、前の履歴を手放す
        self.history = None;
        let title = match self.repos.active_path() {
            Some(path) => {
                let (path, started, bench) = (path.to_owned(), self.started, self.bench.take());
                let title = format!("{} - yalgi", repo_name(&path));
                let history = cx.new(|cx| HistoryView::new(path, started, bench, cx));
                let subscription = cx.observe(&history, |_, _, cx| cx.notify());
                self.history = Some((history, subscription));
                title
            }
            None => "yalgi".into(),
        };
        window.set_window_title(&title);
        cx.notify();
    }

    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.repos.active == Some(index) {
            return;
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
        if was_active {
            self.open_active(window, cx);
        }
        cx.notify();
    }

    fn pick_folder(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("追加".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = picked.await;
            this.update_in(cx, |this, window, cx| match result {
                Ok(Ok(Some(paths))) => paths.iter().for_each(|path| this.add(path, window, cx)),
                Ok(Err(error)) => {
                    this.error = Some(format!("フォルダを選べませんでした: {error}").into());
                    cx.notify();
                }
                // 選ばずに閉じた
                Ok(Ok(None)) | Err(_) => {}
            })
            .ok();
        })
        .detach();
    }

    fn render_repo(&self, index: usize, path: &Path, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let active = self.repos.active == Some(index);
        let parent = path.parent().map(|parent| parent.display().to_string()).unwrap_or_default();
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
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(repo_name(path)))
                    .child(div().truncate().text_xs().text_color(rgb(0x7a7f87)).child(parent)),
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
        let branches = history.read(cx).branches();
        range
            .filter_map(|index| Some((index, branches.get(index)?)))
            .map(|(index, branch)| {
                let (oid, history) = (branch.oid, history.clone());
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
                    .on_click(move |_, _, cx| history.update(cx, |history, cx| history.show_commit(oid, cx)))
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
                header("リポジトリ").child(
                    div()
                        .id("add")
                        .px_2()
                        .rounded_sm()
                        .bg(rgb(0x2f3239))
                        .hover(|this| this.bg(rgb(0x3a3e46)))
                        .cursor_pointer()
                        .on_click(cx.listener(Self::pick_folder))
                        .child("＋ 追加"),
                ),
            )
            .children(
                self.error.clone().map(|error| div().px_2().pb_1().text_xs().text_color(rgb(0xf2777a)).child(error)),
            )
            .child(div().id("repos").flex().flex_col().flex_1().min_h_0().overflow_y_scroll().children(repos))
            .child(header("ブランチ").border_t_1().border_color(rgb(0x2f3239)))
            .child(uniform_list("branches", branch_count, cx.processor(Self::render_branches)).flex_1().min_h_0())
    }
}

fn repo_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match &self.history {
            Some((history, _)) => history.clone().into_any_element(),
            None => div()
                .flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_color(rgb(0xa0a4ab))
                .child("左上の「＋ 追加」からリポジトリを追加してください")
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
