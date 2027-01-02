//! 履歴の上に置く、リモートとのやり取りと退避のボタン。

use std::path::PathBuf;

use gpui::{
    AnyElement, Context, EventEmitter, MouseButton, SharedString, Stateful, Svg, Window, deferred, div, prelude::*, px,
    rgb, svg,
};

use crate::git::{self, Operation, Status};

pub const TOOLBAR_HEIGHT: f32 = 36.;
const BUTTON_HEIGHT: f32 = 24.;

pub struct Toolbar {
    path: PathBuf,
    status: Status,
    /// 選んだリモート。選ぶまでは、チェックアウト中のブランチに合わせて決まる
    chosen: Option<String>,
    choosing: bool,
    running: bool,
    /// 実行中の操作か、終わった操作の結果
    message: SharedString,
    error: Option<SharedString>,
}

/// 操作が終わり、リポジトリが変わったかもしれない
pub struct Finished;

impl EventEmitter<Finished> for Toolbar {}

impl Toolbar {
    pub fn new(path: PathBuf, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            path,
            status: Status::default(),
            chosen: None,
            choosing: false,
            running: false,
            message: SharedString::default(),
            error: None,
        };
        this.refresh(cx);
        this
    }

    /// リモートやブランチが外で変わっていないか、裏で読み直す。
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let path = self.path.clone();
        let task = cx.background_executor().spawn(async move { Status::read(&path) });
        cx.spawn(async move |this, cx| {
            // 読めないリポジトリのエラーは、履歴のほうに出る
            let status = task.await.unwrap_or_default();
            this.update(cx, |this, cx| {
                if this.status != status {
                    this.status = status;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn remote(&self) -> Option<&str> {
        let chosen = self.chosen.as_ref().filter(|name| self.status.remotes.contains(name));
        chosen.map(|name| &**name).or_else(|| self.status.default_remote())
    }

    fn run(&mut self, operation: Operation, cx: &mut Context<Self>) {
        if self.running || !self.status.allows(operation) {
            return;
        }
        let remote = self.remote().unwrap_or_default().to_owned();
        self.running = true;
        self.error = None;
        self.message = match operation {
            Operation::Fetch => format!("Fetching from {remote}…"),
            Operation::Pull => format!("Pulling from {remote}…"),
            Operation::Push => format!("Pushing to {remote}…"),
            Operation::Stash => "Stashing…".into(),
            Operation::Pop => "Restoring…".into(),
        }
        .into();
        let (path, branch) = (self.path.clone(), self.status.branch.clone());
        let task =
            cx.background_executor().spawn(async move { git::run(&path, operation, &remote, branch.as_deref()) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.running = false;
                this.message = SharedString::default();
                match result {
                    Ok(message) => this.message = message.into(),
                    Err(error) => this.error = Some(error.into()),
                }
                this.refresh(cx);
                cx.emit(Finished);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn render_button(&self, label: &'static str, operation: Operation, cx: &mut Context<Self>) -> AnyElement {
        let enabled = !self.running && self.status.allows(operation);
        let icon = match operation {
            Operation::Fetch => &include_bytes!("../assets/fetch.svg")[..],
            Operation::Pull => &include_bytes!("../assets/pull.svg")[..],
            Operation::Push => &include_bytes!("../assets/push.svg")[..],
            Operation::Stash => &include_bytes!("../assets/stash.svg")[..],
            Operation::Pop => &include_bytes!("../assets/pop.svg")[..],
        };
        let color = rgb(if enabled { 0xe3e5e8 } else { 0x6b7079 });
        button(label)
            .when(enabled, |this| {
                this.cursor_pointer()
                    .hover(|this| this.bg(rgb(0x3a3e46)))
                    .on_click(cx.listener(move |this, _, _, cx| this.run(operation, cx)))
            })
            .text_color(color)
            .child(button_icon(icon).text_color(color))
            .child(label)
            // 戻せる退避の数
            .when(operation == Operation::Pop && self.status.stashes > 0, |this| {
                this.child(div().text_color(rgb(0xa0a4ab)).child(self.status.stashes.to_string()))
            })
            .into_any_element()
    }

    /// リモートを選ぶプルダウン。1 つしかなくても、使えないように見えないよう同じ形で出す。
    fn render_remote(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let name = SharedString::from(self.remote()?.to_owned());
        let gray = rgb(0xa0a4ab);
        let chevron = svg().flex_none().data(&include_bytes!("../assets/chevron-down.svg")[..]).size(px(12.));
        let opener = button("remote")
            .cursor_pointer()
            .hover(|this| this.bg(rgb(0x3a3e46)))
            // 開いている間は、メニューの外を押したときの処理が閉じる。ここでも受け取ると、また開いてしまう
            .when(!self.choosing, |this| {
                this.on_click(cx.listener(|this, _, _, cx| {
                    this.choosing = true;
                    cx.notify();
                }))
            })
            .child(div().max_w(px(160.)).truncate().child(name.clone()))
            .child(chevron.text_color(gray));
        let menu = self.choosing.then(|| {
            let items = self.status.remotes.iter().enumerate().map(|(index, remote)| {
                let choice = remote.clone();
                div()
                    .id(index)
                    .flex()
                    .items_center()
                    .h(px(26.))
                    .px_2()
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(|this| this.bg(rgb(0x3a3e46)))
                    .when(**remote == *name, |this| this.bg(rgb(0x2f3239)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.chosen = Some(choice.clone());
                        this.choosing = false;
                        cx.notify();
                    }))
                    .child(div().max_w(px(300.)).truncate().child(remote.clone()))
            });
            let menu = div()
                .id("remotes")
                .occlude()
                .absolute()
                .top(px(BUTTON_HEIGHT + 2.))
                .left_0()
                .min_w(px(120.))
                .max_h(px(320.))
                .overflow_y_scroll()
                .p_1()
                .rounded_md()
                .border_1()
                .border_color(rgb(0x3a3e46))
                .bg(rgb(0x23262c))
                .shadow_md()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.choosing = false;
                    cx.notify();
                }))
                .children(items);
            deferred(menu)
        });
        // メニューの左端をボタンに揃えるため、見出しは外に置く
        let picker = div().relative().child(opener).children(menu);
        let label = div().text_color(gray).child("Remote:");
        Some(div().flex().flex_none().items_center().gap(px(6.)).ml_3().child(label).child(picker).into_any_element())
    }

    /// 履歴の高さを変えないように、エラーは帯の下に重ねて出す。
    fn render_error(&self, error: SharedString, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let lines = error.lines().map(|line| div().child(line.to_owned())).collect::<Vec<_>>();
        deferred(
            div()
                .occlude()
                .absolute()
                .top(px(TOOLBAR_HEIGHT))
                .left_0()
                .w_full()
                .flex()
                .items_start()
                .gap_2()
                .p_2()
                .border_b_1()
                .border_color(rgb(0xf2777a))
                .bg(rgb(0x33262a))
                .child(div().id("error").flex_1().min_w_0().max_h(px(200.)).overflow_y_scroll().children(lines))
                .child(
                    div()
                        .id("close-error")
                        .flex_none()
                        .px_1()
                        .rounded_sm()
                        .cursor_pointer()
                        .hover(|this| this.bg(rgb(0x5a3a40)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.error = None;
                            cx.notify();
                        }))
                        .child("×"),
                ),
        )
    }
}

/// 帯や見出しに置くボタンの、共通の見た目
pub fn button(id: &'static str) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap_1()
        .h(px(BUTTON_HEIGHT))
        .px_2()
        .rounded_sm()
        .bg(rgb(0x2f3239))
        .text_xs()
}

/// ボタンの文字の前に付けるアイコン
pub fn button_icon(data: &'static [u8]) -> Svg {
    svg().flex_none().data(data).size(px(13.))
}

impl Render for Toolbar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .w_full()
            .h(px(TOOLBAR_HEIGHT))
            .px_2()
            .bg(rgb(0x17191d))
            .border_b_1()
            .border_color(rgb(0x2f3239))
            .text_xs()
            .child(self.render_button("Stash", Operation::Stash, cx))
            .child(self.render_button("Pop", Operation::Pop, cx))
            .child(div().flex_none().mx_2().w(px(1.)).h(px(16.)).bg(rgb(0x3a3e46)))
            .child(self.render_button("Fetch", Operation::Fetch, cx))
            .child(self.render_button("Pull", Operation::Pull, cx))
            .child(self.render_button("Push", Operation::Push, cx))
            .children(self.render_remote(cx))
            .child(div().flex_1().min_w_0().ml_2().truncate().text_color(rgb(0xa0a4ab)).child(self.message.clone()))
            .children(self.error.clone().map(|error| self.render_error(error, cx)))
    }
}
