//! 画面で使うフォント。どれも OS に最初から入っている。

use gpui::{Font, FontFallbacks, font};

/// 日時に使う等幅のフォント
pub const MONOSPACE: &str = if cfg!(target_os = "macos") { "Menlo" } else { "Consolas" };

/// Verdana にない日本語に使う。Windows では、横幅が広く小さくても読みやすい BIZ UDPゴシックにする。
const JAPANESE: &str = if cfg!(target_os = "macos") { "Hiragino Sans" } else { "BIZ UDPGothic" };

pub fn ui() -> Font {
    Font { fallbacks: Some(FontFallbacks::from_fonts(vec![JAPANESE.into()])), ..font("Verdana") }
}
