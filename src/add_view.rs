//! リポジトリを追加する画面。ワークスペースを選ぶと、その中のリポジトリが並ぶ。

use std::path::{Path, PathBuf};

use gpui::{
    Context, Entity, EventEmitter, FocusHandle, KeyDownEvent, PathPromptOptions, SharedString, Subscription, Task,
    Window, div, prelude::*, px, rgb,
};

use crate::{
    text_field::{FieldEvent, TextField},
    workspace::{self, Workspaces, folder_name},
};

const NICKNAME_CHARS: usize = 40;

pub enum AddEvent {
    Picked(PathBuf),
    Closed,
}

enum Scan {
    Running,
    Found(Vec<PathBuf>),
    Failed(SharedString),
}

pub struct AddView {
    pub focus: FocusHandle,
    workspaces: Entity<Workspaces>,
    selected: Option<usize>,
    nickname: Entity<TextField>,
    scan: Scan,
    /// 選び直したら、前の走査の結果は捨てる
    scan_task: Option<Task<()>>,
    /// 左の一覧にあるリポジトリ
    added: Vec<PathBuf>,
    error: Option<SharedString>,
    _subscription: Subscription,
}

impl EventEmitter<AddEvent> for AddView {}

impl AddView {
    pub fn new(
        workspaces: Entity<Workspaces>,
        selected: Option<usize>,
        added: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let nickname =
            cx.new(|cx| TextField::new("ニックネーム（任意）", NICKNAME_CHARS, |c| (!c.is_control()).then_some(c), cx));
        let subscription = cx.subscribe_in(&nickname, window, |this, field, event, window, cx| match event {
            FieldEvent::Changed => {
                let text = field.read(cx).text().trim().to_owned();
                let Some(index) = this.selected else { return };
                this.workspaces.update(cx, |workspaces, cx| {
                    workspaces.items[index].nickname = text;
                    cx.notify();
                });
                cx.notify();
            }
            FieldEvent::Submitted | FieldEvent::Cancelled => this.focus.focus(window, cx),
        });
        let mut this = Self {
            focus: cx.focus_handle(),
            workspaces,
            selected: None,
            nickname,
            scan: Scan::Running,
            scan_task: None,
            added,
            error: None,
            _subscription: subscription,
        };
        this.select(selected, cx);
        this
    }

    pub fn set_added(&mut self, added: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.added = added;
        cx.notify();
    }

    fn select(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        self.selected = index;
        self.error = None;
        self.scan = Scan::Running;
        self.scan_task = None;
        cx.notify();
        let Some(index) = index else { return };
        let workspace = &self.workspaces.read(cx).items[index];
        let (path, nickname) = (workspace.path.clone(), workspace.nickname.clone());
        self.nickname.update(cx, |field, cx| field.set_text(nickname, cx));
        let found = cx.background_executor().spawn(async move { workspace::find_repositories(&path) });
        self.scan_task = Some(cx.spawn(async move |this, cx| {
            let result = found.await;
            this.update(cx, |this, cx| {
                this.scan = match result {
                    Ok(paths) => Scan::Found(paths),
                    Err(error) => Scan::Failed(format!("フォルダを読めませんでした: {error}").into()),
                };
                cx.notify();
            })
            .ok();
        }));
    }

    fn add_workspace(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.workspaces.update(cx, |workspaces, cx| {
            cx.notify();
            workspaces.add(path)
        });
        self.select(Some(index), cx);
        // 続けてニックネームを打てるようにする
        let focus = self.nickname.read(cx).focus.clone();
        focus.focus(window, cx);
    }

    /// 登録を消すだけで、フォルダにも追加済みのリポジトリにも触らない。
    fn remove_workspace(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.workspaces.update(cx, |workspaces, cx| {
            workspaces.items.remove(index);
            cx.notify();
            workspaces.items.len()
        });
        match self.selected {
            Some(selected) if selected > index => self.selected = Some(selected - 1),
            Some(selected) if selected == index => {
                self.focus.focus(window, cx);
                self.select(count.checked_sub(1).map(|last| index.min(last)), cx);
            }
            _ => {}
        }
        cx.notify();
    }

    fn pick_folder(
        &mut self,
        prompt: &'static str,
        on_pick: fn(&mut Self, &Path, &mut Window, &mut Context<Self>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = picked.await;
            this.update_in(cx, |this, window, cx| match result {
                Ok(Ok(Some(paths))) => paths.iter().for_each(|path| on_pick(this, path, window, cx)),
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

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            cx.emit(AddEvent::Closed);
        }
    }

    fn render_workspaces(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let rows: Vec<_> =
            self.workspaces.read(cx).items.iter().map(|it| (it.name(), it.path.display().to_string())).collect();
        let rows: Vec<_> = rows
            .into_iter()
            .enumerate()
            .map(|(index, (name, path))| {
                let selected = self.selected == Some(index);
                div()
                    .id(("workspace", index))
                    .group("workspace")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .when(selected, |this| this.bg(rgb(0x2f4a6d)))
                    .when(!selected, |this| this.hover(|this| this.bg(rgb(0x2a2d33))))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.focus.focus(window, cx);
                        this.select(Some(index), cx);
                    }))
                    .child(div().flex_1().min_w_0().child(div().truncate().child(name)).child(path_text(path)))
                    .child(
                        div()
                            .id(("remove-workspace", index))
                            .flex_none()
                            .px_1()
                            .rounded_sm()
                            .invisible()
                            .group_hover("workspace", |this| this.visible())
                            .hover(|this| this.bg(rgb(0x444954)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.remove_workspace(index, window, cx);
                            }))
                            .child("×"),
                    )
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(280.))
            .h_full()
            .gap_2()
            .child(div().flex_none().text_xs().child("ワークスペース"))
            .child(
                div()
                    .id("workspaces")
                    .flex()
                    .flex_col()
                    .flex_initial()
                    .min_h_0()
                    .gap_1()
                    .overflow_y_scroll()
                    .children(rows),
            )
            .child(button("add-workspace", "＋ ワークスペースを追加").on_click(cx.listener(|this, _, window, cx| {
                this.pick_folder("ワークスペースに追加", Self::add_workspace, window, cx)
            })))
    }

    fn render_repositories(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let note = |text: SharedString| div().text_color(rgb(0xa0a4ab)).child(text).into_any_element();
        let column = div().flex().flex_col().flex_1().min_w_0().h_full().gap_2();
        if self.selected.is_none() {
            return column.child(note(
                "リポジトリがたくさん入っているフォルダをワークスペースに追加すると、ここから選べるようになります"
                    .into(),
            ));
        }
        let list = match &self.scan {
            Scan::Running => note("探しています…".into()),
            Scan::Failed(error) => div().text_color(rgb(0xf2777a)).child(error.clone()).into_any_element(),
            Scan::Found(paths) if paths.is_empty() => note("このフォルダの直下に Git リポジトリはありません".into()),
            Scan::Found(paths) => div()
                .id("found")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .children(paths.iter().enumerate().map(|(index, path)| {
                    let (added, picked) = (self.added.contains(path), path.clone());
                    div()
                        .id(("found", index))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_2()
                        .h(px(28.))
                        .px_2()
                        .rounded_sm()
                        .hover(|this| this.bg(rgb(0x2a2d33)))
                        .cursor_pointer()
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(AddEvent::Picked(picked.clone()))))
                        .child(div().flex_1().min_w_0().truncate().child(folder_name(path)))
                        .when(added, |this| {
                            this.child(div().flex_none().text_xs().text_color(rgb(0x7a7f87)).child("追加済み"))
                        })
                }))
                .into_any_element(),
        };
        column
            .child(div().flex_none().text_xs().child("ニックネーム"))
            .child(self.nickname.clone())
            .child(div().flex_none().mt_2().text_xs().child("追加するリポジトリ"))
            .child(list)
    }
}

/// 長いパスは、見分けのつく末尾を残して省略する。
fn path_text(path: String) -> gpui::Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis_start()
        .text_xs()
        .text_color(rgb(0x7a7f87))
        .child(path)
}

fn button(id: &'static str, label: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(28.))
        .px_2()
        .rounded_sm()
        .bg(rgb(0x2f3239))
        .hover(|this| this.bg(rgb(0x3a3e46)))
        .cursor_pointer()
        .child(label)
}

impl Render for AddView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .flex()
            .flex_col()
            .size_full()
            .p_4()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().text_base().child("リポジトリを追加"))
                    .child(button("pick-repository", "フォルダを直接選ぶ…").on_click(cx.listener(
                        |this, _, window, cx| {
                            this.pick_folder(
                                "追加",
                                |_, path, _, cx| cx.emit(AddEvent::Picked(path.to_owned())),
                                window,
                                cx,
                            )
                        },
                    )))
                    .child(button("close", "閉じる").on_click(cx.listener(|_, _, _, cx| cx.emit(AddEvent::Closed)))),
            )
            .children(self.error.clone().map(|error| div().flex_none().text_color(rgb(0xf2777a)).child(error)))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap_4()
                    .child(self.render_workspaces(cx))
                    .child(self.render_repositories(cx)),
            )
    }
}
