//! ワークスペース (リポジトリがたくさん入っているフォルダ) の一覧と、その保存。

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use crate::storage;

#[derive(Debug, PartialEq, Eq)]
pub struct Workspace {
    pub path: PathBuf,
    /// 付けていなければ空
    pub nickname: String,
}

impl Workspace {
    /// ニックネーム。付けていなければフォルダ名
    pub fn name(&self) -> String {
        if self.nickname.is_empty() { folder_name(&self.path) } else { self.nickname.clone() }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Workspaces {
    pub items: Vec<Workspace>,
}

impl Workspaces {
    /// 追加した位置を返す。登録済みなら、その位置を返す。
    pub fn add(&mut self, path: &Path) -> usize {
        let path: PathBuf = path.components().collect();
        self.items.iter().position(|it| it.path == path).unwrap_or_else(|| {
            self.items.push(Workspace { path, nickname: String::new() });
            self.items.len() - 1
        })
    }

    /// `path` を含むワークスペース。入れ子なら、いちばん内側を選ぶ。
    pub fn containing(&self, path: &Path) -> Option<usize> {
        let depth = |index: &usize| self.items[*index].path.components().count();
        let contains = |index: &usize| self.items[*index].path != path && path.starts_with(&self.items[*index].path);
        (0..self.items.len()).filter(contains).max_by_key(depth)
    }

    pub fn load(file: &Path) -> io::Result<Self> {
        Ok(Self::parse(&storage::read(file)?))
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        storage::write(file, &self.format())
    }

    /// 1 行に 1 つ、ニックネーム、タブ、パスの順に書く。
    fn format(&self) -> String {
        self.items.iter().map(|it| format!("{}\t{}\n", it.nickname, it.path.display())).collect()
    }

    fn parse(text: &str) -> Self {
        let items = text
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .filter(|(_, path)| !path.is_empty())
            .map(|(nickname, path)| Workspace { path: path.into(), nickname: nickname.into() })
            .collect();
        Self { items }
    }
}

pub fn folder_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

/// フォルダの直下にあるリポジトリを、名前の順に返す。
pub fn find_repositories(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut paths: Vec<_> = fs::read_dir(dir)?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.join(".git").exists())
        .collect();
    paths.sort_by_cached_key(|path| path.file_name().map(|name| name.to_string_lossy().to_lowercase()));
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_innermost_workspace() {
        let mut workspaces = Workspaces::default();
        for path in ["/code", "/code/work", "/code/work/"] {
            workspaces.add(Path::new(path));
        }
        assert_eq!(workspaces.items.len(), 2);
        for (path, expected) in
            [("/code/a", Some(0)), ("/code/work/b", Some(1)), ("/code/work", Some(0)), ("/codec/a", None)]
        {
            assert_eq!(workspaces.containing(Path::new(path)), expected, "{path}");
        }
    }

    #[test]
    fn survives_saving() {
        let mut workspaces = Workspaces::default();
        workspaces.add(Path::new("/仕事 用"));
        workspaces.add(Path::new("/other"));
        workspaces.items[0].nickname = "会社 *".into();
        assert_eq!(Workspaces::parse(&workspaces.format()), workspaces);
    }

    #[test]
    fn lists_only_direct_repositories() {
        let dir = std::env::temp_dir().join(format!("yalgi-workspace-{}", std::process::id()));
        for name in ["b", "A", "plain/nested"] {
            git2::Repository::init(dir.join(name)).unwrap();
        }
        assert_eq!(find_repositories(&dir).unwrap(), [dir.join("A"), dir.join("b")]);
        assert!(find_repositories(&dir.join("missing")).is_err());
        fs::remove_dir_all(&dir).ok();
    }
}
