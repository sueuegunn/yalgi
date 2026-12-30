//! 画面で使うフォント。どれも Windows に最初から入っている。

use gpui::{Font, FontFallbacks, font};

/// 日時に使う等幅のフォント
pub const MONOSPACE: &str = "Consolas";

/// 英数字は Verdana。Verdana にない日本語は、横幅が広く小さくても読みやすい BIZ UDPゴシックで出す。
pub fn ui() -> Font {
    Font { fallbacks: Some(FontFallbacks::from_fonts(vec!["BIZ UDPGothic".into()])), ..font("Verdana") }
}
