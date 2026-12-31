//! 次に開いたときも引き継ぐ、画面の設定。

use std::{io, path::Path};

use crate::{columns::Columns, storage};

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
    pub columns: Columns,
}

impl Default for Settings {
    fn default() -> Self {
        Self { view: ViewMode::default(), names_row: true, columns: Columns::default() }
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
        format!("view={view}\nnames_row={names_row}\ncolumns={}\n", self.columns.format())
    }

    fn parse(text: &str) -> Self {
        let mut settings = Self::default();
        for line in text.lines() {
            match line {
                "view=overview" => settings.view = ViewMode::Overview,
                "names_row=off" => settings.names_row = false,
                _ => {
                    if let Some(columns) = line.strip_prefix("columns=") {
                        settings.columns = Columns::parse(columns);
                    }
                }
            }
        }
        settings
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::columns::Column;

    #[test]
    fn survives_saving() {
        let all_hidden = Columns::parse("");
        for (view, names_row, columns) in [
            (ViewMode::Full, true, Columns::default().toggle(Column::Hash).move_before(Column::Hash, None)),
            (ViewMode::Overview, false, all_hidden),
        ] {
            let settings = Settings { view, names_row, columns };
            assert_eq!(Settings::parse(&settings.format()), settings);
        }
        assert_eq!(Settings::parse("unknown=1\nview=other\nnames_row=other\n"), Settings::default());
    }
}
