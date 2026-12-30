//! 次に開いたときも引き継ぐ、画面の設定。

use std::{io, path::Path};

use crate::storage;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewMode {
    /// すべてのコミットを並べる
    #[default]
    Full,
    /// 枝の先頭・分岐元・マージだけを並べる
    Overview,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub view: ViewMode,
    /// ブランチ名やタグ名を、コミットメッセージとは別の行に並べるか
    pub names_row: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { view: ViewMode::default(), names_row: true }
    }
}

impl Settings {
    pub fn load(file: &Path) -> io::Result<Self> {
        Ok(Self::parse(&storage::read(file)?))
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        storage::write(file, &self.format())
    }

    /// 1 行に 1 つ、`名前=値` の形で書く。
    fn format(&self) -> String {
        let view = match self.view {
            ViewMode::Full => "full",
            ViewMode::Overview => "overview",
        };
        let names_row = if self.names_row { "on" } else { "off" };
        format!("view={view}\nnames_row={names_row}\n")
    }

    fn parse(text: &str) -> Self {
        let mut settings = Self::default();
        for line in text.lines() {
            match line {
                "view=overview" => settings.view = ViewMode::Overview,
                "names_row=off" => settings.names_row = false,
                _ => {}
            }
        }
        settings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_saving() {
        for (view, names_row) in [(ViewMode::Full, true), (ViewMode::Overview, false)] {
            let settings = Settings { view, names_row };
            assert_eq!(Settings::parse(&settings.format()), settings);
        }
        assert_eq!(Settings::parse("unknown=1\nview=other\nnames_row=other\n"), Settings::default());
    }
}
