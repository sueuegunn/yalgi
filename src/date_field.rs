//! 日時を打つ 1 行の入力欄。末尾への追加と削除だけができる。

use std::ops::Range;

use gpui::{
    Bounds, Context, ElementInputHandler, EntityInputHandler, EventEmitter, FocusHandle, KeyDownEvent, MouseButton,
    Pixels, Point, UTF16Selection, Window, canvas, div, prelude::*, px, rgb,
};

const MAX_CHARS: usize = 16;

/// Enter で確定した文字列
pub struct Submitted(pub String);

pub struct DateField {
    pub focus: FocusHandle,
    text: String,
    /// IME で変換中の文字列
    composing: String,
    pub invalid: bool,
}

impl EventEmitter<Submitted> for DateField {}

impl DateField {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self { focus: cx.focus_handle(), text: String::new(), composing: String::new(), invalid: false }
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.composing.is_empty() {
            return;
        }
        match event.keystroke.key.as_str() {
            "enter" => cx.emit(Submitted(self.text.clone())),
            "backspace" => {
                self.text.pop();
            }
            "escape" => self.text.clear(),
            // 残りの文字は入力ハンドラーに届く
            _ => return,
        }
        self.invalid = false;
        cx.stop_propagation();
        cx.notify();
    }

    fn utf16_len(&self) -> usize {
        self.text.encode_utf16().count()
    }
}

/// 日本語入力のままでも打てるように全角を半角にし、日時に使わない文字を捨てる。
fn normalize(text: &str) -> impl Iterator<Item = char> {
    text.chars().filter_map(|c| match c {
        '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32),
        'ー' | '－' | '−' => Some('-'),
        '／' | '・' => Some('/'),
        '：' => Some(':'),
        '\u{3000}' => Some(' '),
        '0'..='9' | '-' | '/' | ':' | ' ' => Some(c),
        _ => None,
    })
}

impl EntityInputHandler for DateField {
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
        let room = MAX_CHARS.saturating_sub(self.text.len());
        self.text.extend(normalize(text).take(room));
        self.invalid = false;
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

impl Render for DateField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let empty = self.text.is_empty() && self.composing.is_empty();
        let border = match (self.invalid, focused) {
            (true, _) => rgb(0xf2777a),
            (false, true) => rgb(0x4f9cf9),
            (false, false) => rgb(0x3a3e46),
        };
        let (entity, focus) = (cx.entity(), self.focus.clone());
        div()
            .id("date")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.focus.focus(window, cx)))
            .relative()
            .flex()
            .items_center()
            .w(px(170.))
            .h(px(24.))
            .px_2()
            .rounded_sm()
            .border_1()
            .border_color(border)
            .bg(rgb(0x1e2025))
            .cursor_text()
            .when(empty, |this| this.child(div().text_color(rgb(0x7a7f87)).child("例: 2024-05-10")))
            .child(self.text.clone())
            .child(div().underline().child(self.composing.clone()))
            .when(focused && !empty, |this| this.child(div().w(px(1.)).h(px(14.)).bg(rgb(0xe3e5e8))))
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

#[cfg(test)]
mod tests {
    #[test]
    fn normalizes_full_width_input() {
        assert_eq!(super::normalize("２０２４ー０５－10　１３：４５年a").collect::<String>(), "2024-05-10 13:45");
    }
}
