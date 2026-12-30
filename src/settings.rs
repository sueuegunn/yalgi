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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    pub view: ViewMode,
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
        format!("view={view}\n")
    }

    fn parse(text: &str) -> Self {
        let mut settings = Self::default();
        for line in text.lines() {
            if line == "view=overview" {
                settings.view = ViewMode::Overview;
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
        for view in [ViewMode::Full, ViewMode::Overview] {
            let settings = Settings { view };
            assert_eq!(Settings::parse(&settings.format()), settings);
        }
        assert_eq!(Settings::parse("unknown=1\nview=other\n"), Settings::default());
    }
}
