//! 1 行の入力欄。末尾への追加と削除だけができる。

use std::ops::Range;

use gpui::{
    Bounds, Context, ElementInputHandler, EntityInputHandler, EventEmitter, FocusHandle, KeyDownEvent, MouseButton,
    Pixels, Point, UTF16Selection, Window, canvas, div, prelude::*, px, rgb,
};

pub enum FieldEvent {
    Changed,
    /// Enter
    Submitted,
    /// Escape
    Cancelled,
}

pub struct TextField {
    pub focus: FocusHandle,
    text: String,
    /// IME で変換中の文字列
    composing: String,
    placeholder: &'static str,
    max_chars: usize,
    /// 文字を出さずに空けておく、右端の幅
    pub right_padding: f32,
}

impl EventEmitter<FieldEvent> for TextField {}

impl TextField {
    pub fn new(placeholder: &'static str, max_chars: usize, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            text: String::new(),
            composing: String::new(),
            placeholder,
            max_chars,
            right_padding: 8.,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// 変換中の文字もないか
    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && self.composing.is_empty()
    }

    /// 中身を入れ替える。`Changed` は送らない。
    pub fn set_text(&mut self, text: String, cx: &mut Context<Self>) {
        self.text = text;
        self.composing.clear();
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.composing.is_empty() {
            // 変換の取り消しを、画面を閉じる操作にしない
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
            }
            return;
        }
        match event.keystroke.key.as_str() {
            "enter" => cx.emit(FieldEvent::Submitted),
            "backspace" => {
                self.text.pop();
                cx.emit(FieldEvent::Changed);
            }
            "escape" => cx.emit(FieldEvent::Cancelled),
            // 残りの文字は入力ハンドラーに届く
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn utf16_len(&self) -> usize {
        self.text.encode_utf16().count()
    }
}

impl EntityInputHandler for TextField {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let end = self.utf16_len() + self.composing.encode_utf16().count();
        Some(UTF16Selection { range: end..end, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let start = self.utf16_len();
        (!self.composing.is_empty()).then(|| start..start + self.composing.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.composing.clear();
        cx.notify();
    }

    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.composing.clear();
        let room = self.max_chars.saturating_sub(self.text.chars().count());
        self.text.extend(text.chars().filter(|c| !c.is_control()).take(room));
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composing = text.into();
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(bounds)
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let empty = self.is_empty();
        let border = if focused { rgb(0x4f9cf9) } else { rgb(0x3a3e46) };
        let (entity, focus) = (cx.entity(), self.focus.clone());
        div()
            .id("field")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.focus.focus(window, cx)))
            .relative()
            .flex()
            .items_center()
            .w_full()
            .flex_none()
            .overflow_hidden()
            .whitespace_nowrap()
            .h(px(24.))
            .pl_2()
            .pr(px(self.right_padding))
            .rounded_sm()
            .border_1()
            .border_color(border)
            .bg(rgb(0x1e2025))
            .cursor_text()
            .child(
                // 収まらないときは、入力している末尾のほうを見せる
                div().flex().flex_1().min_w_0().justify_end().overflow_hidden().child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .min_w_full()
                        .when(empty, |this| this.child(div().text_color(rgb(0x7a7f87)).child(self.placeholder)))
                        .child(self.text.clone())
                        .child(div().underline().child(self.composing.clone()))
                        .when(focused && !empty, |this| {
                            this.child(div().flex_none().w(px(1.)).h(px(14.)).bg(rgb(0xe3e5e8)))
                        }),
                ),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx)
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}
