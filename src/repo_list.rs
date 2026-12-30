//! 左側に並べるリポジトリの一覧と、その保存。

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use git2::Repository;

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

    pub fn active_path(&self) -> Option<&Path> {
        self.active.map(|index| &*self.paths[index])
    }

    pub fn load(file: &Path) -> io::Result<Self> {
        match fs::read_to_string(file) {
            Ok(text) => Ok(Self::parse(&text)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        // 書いている途中で終了しても、前の一覧が壊れないようにする
        let temporary = file.with_extension("tmp");
        fs::write(&temporary, self.format())?;
        fs::rename(temporary, file)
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

/// 一覧の保存先。環境変数 `YALGI_CONFIG_DIR` で変えられる。
pub fn default_file() -> Option<PathBuf> {
    let dir = match std::env::var_os("YALGI_CONFIG_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => dirs::config_dir()?.join("yalgi"),
    };
    Some(dir.join("repositories.txt"))
}

#[cfg(test)]
mod tests {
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
