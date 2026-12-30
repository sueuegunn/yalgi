//! 左側に並べるリポジトリの一覧と、その保存。

use std::{
    io,
    path::{Path, PathBuf},
};

use git2::Repository;

use crate::storage;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct RepoList {
    pub paths: Vec<PathBuf>,
    pub active: Option<usize>,
}

impl RepoList {
    /// リポジトリの中のどのフォルダを指しても、そのリポジトリとして追加し、選択する。
    pub fn add(&mut self, path: &Path) -> Result<(), git2::Error> {
        let repo = Repository::discover(path)?;
        // 区切り文字や末尾の `/` の違いで、同じ場所が 2 つ並ばないようにする
        let root: PathBuf = repo.workdir().unwrap_or(repo.path()).components().collect();
        let index = self.paths.iter().position(|it| *it == root).unwrap_or_else(|| {
            self.paths.push(root);
            self.paths.len() - 1
        });
        self.active = Some(index);
        Ok(())
    }

    /// 一覧から外す。選択中のものを外したら、隣を選ぶ。
    pub fn remove(&mut self, index: usize) {
        self.paths.remove(index);
        self.active = match self.active {
            Some(active) if active > index => Some(active - 1),
            Some(active) if active == index => self.paths.len().checked_sub(1).map(|last| active.min(last)),
            active => active,
        };
    }

    /// `from` 番目を、いま `gap` 番目の前にあるすき間へ移す。選択中のリポジトリは変えない。
    pub fn move_to(&mut self, from: usize, gap: usize) {
        let to = if gap > from { gap - 1 } else { gap };
        let path = self.paths.remove(from);
        self.paths.insert(to, path);
        self.active = self.active.map(|active| {
            if active == from {
                return to;
            }
            let without = active - usize::from(active > from);
            without + usize::from(without >= to)
        });
    }

    pub fn active_path(&self) -> Option<&Path> {
        self.active.map(|index| &*self.paths[index])
    }

    pub fn load(file: &Path) -> io::Result<Self> {
        Ok(Self::parse(&storage::read(file)?))
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        storage::write(file, &self.format())
    }

    /// 1 行に 1 つ、選択中のものは `* `、ほかは空白 2 つに続けてパスを書く。
    fn format(&self) -> String {
        let line = |(index, path): (usize, &PathBuf)| {
            let mark = if self.active == Some(index) { "* " } else { "  " };
            format!("{mark}{}\n", path.display())
        };
        self.paths.iter().enumerate().map(line).collect()
    }

    fn parse(text: &str) -> Self {
        let mut list = Self::default();
        for line in text.lines() {
            let Some((mark, path)) = line.split_at_checked(2).filter(|(_, path)| !path.is_empty()) else { continue };
            if mark == "* " {
                list.active = Some(list.paths.len());
            }
            list.paths.push(path.into());
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn list(paths: &[&str], active: Option<usize>) -> RepoList {
        RepoList { paths: paths.iter().map(PathBuf::from).collect(), active }
    }

    #[test]
    fn removing_keeps_a_sensible_selection() {
        for (active, removed, expected) in [(2, 0, Some(1)), (0, 2, Some(0)), (1, 1, Some(1)), (2, 2, Some(1))] {
            let mut repos = list(&["a", "b", "c"], Some(active));
            repos.remove(removed);
            assert_eq!(repos.active, expected);
        }
        let mut repos = list(&["a"], Some(0));
        repos.remove(0);
        assert_eq!(repos, RepoList::default());
    }

    #[test]
    fn moving_keeps_the_selected_repository() {
        for (from, gap, expected) in [
            (0, 3, ["b", "c", "a"]),
            (2, 0, ["c", "a", "b"]),
            (0, 2, ["b", "a", "c"]),
            (1, 1, ["a", "b", "c"]),
            (1, 2, ["a", "b", "c"]),
        ] {
            for active in 0..3 {
                let mut repos = list(&["a", "b", "c"], Some(active));
                let selected = repos.active_path().unwrap().to_owned();
                repos.move_to(from, gap);
                assert_eq!(repos.paths, list(&expected, None).paths);
                assert_eq!(repos.active_path(), Some(&*selected));
            }
        }
    }

    #[test]
    fn adds_each_repository_once_and_survives_saving() {
        let dir = std::env::temp_dir().join(format!("yalgi-list-{}", std::process::id()));
        for name in ["一つ目", "second"] {
            Repository::init(dir.join(name)).unwrap();
        }
        fs::create_dir_all(dir.join("second/sub")).unwrap();
        let file = dir.join("config/repositories.txt");
        let mut repos = RepoList::load(&file).unwrap();
        repos.add(&dir.join("一つ目")).unwrap();
        repos.add(&dir.join("second")).unwrap();
        repos.add(&dir.join("second/sub")).unwrap();
        assert_eq!((repos.paths.len(), repos.active), (2, Some(1)));
        assert!(repos.add(&dir.join("missing")).is_err());

        repos.save(&file).unwrap();
        repos.active = Some(0);
        repos.save(&file).unwrap();
        assert_eq!(RepoList::load(&file).unwrap(), repos);
        fs::remove_dir_all(&dir).ok();
    }
}
