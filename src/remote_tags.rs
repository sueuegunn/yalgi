//! タグがリモートにもあるかを調べる。
//!
//! ブランチの `origin/main` のような写しがタグにはないので、リモートに問い合わせるしかない。
//! 認証の設定をそのまま使えるように、git コマンドに任せる。

use std::{
    collections::BTreeSet,
    path::Path,
    process::{Command, Stdio},
};

use git2::Repository;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteTags {
    /// どれかのリモートにあるタグの名前
    names: BTreeSet<String>,
    /// すべてのリモートから答えが返ったか。そうでなければ、`names` にないタグのことはわからない
    complete: bool,
}

impl RemoteTags {
    #[cfg(test)]
    pub fn known(names: &[&str]) -> Self {
        Self { names: names.iter().map(|name| name.to_string()).collect(), complete: true }
    }

    pub fn has(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    /// どのリモートにもないと確かめられたか
    pub fn lacks(&self, name: &str) -> bool {
        self.complete && !self.has(name)
    }

    /// 名前の順
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.names.iter().map(|name| &**name)
    }

    /// 新しい答えに置き換える。一部のリモートに繋がらなかったなら、前にわかったことを残す。
    pub fn update(&mut self, newer: Self) {
        if newer.complete {
            *self = newer;
        } else {
            self.names.extend(newer.names);
        }
    }
}

/// すべてのリモートに問い合わせる。時間がかかるので裏で呼ぶ。
pub fn fetch(path: &Path) -> RemoteTags {
    let Ok(repo) = Repository::discover(path) else { return RemoteTags::default() };
    let Ok(remotes) = repo.remotes() else { return RemoteTags::default() };
    let mut tags = RemoteTags { complete: true, ..Default::default() };
    for remote in remotes.iter_bytes() {
        match list(repo.path(), &String::from_utf8_lossy(remote)) {
            Some(names) => tags.names.extend(names),
            None => tags.complete = false,
        }
    }
    tags
}

fn list(git_dir: &Path, remote: &str) -> Option<Vec<String>> {
    let mut command = Command::new("git");
    command.arg("--git-dir").arg(git_dir).args(["ls-remote", "--tags", "--refs", "--", remote]);
    // 裏で勝手に問い合わせるので、パスワードなどを尋ねる画面は出させない
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "")
        .env("GCM_INTERACTIVE", "never")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command.output().ok().filter(|output| output.status.success())?;
    let text = String::from_utf8_lossy(&output.stdout);
    Some(text.lines().filter_map(|line| Some(line.split_once("\trefs/tags/")?.1.to_owned())).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_tags_that_are_only_local() {
        let dir = std::env::temp_dir().join(format!("yalgi-remote-tags-{}", std::process::id()));
        let remote = Repository::init(dir.join("remote")).unwrap();
        let who = git2::Signature::now("a", "a@example.com").unwrap();
        let tree = remote.find_tree(remote.treebuilder(None).unwrap().write().unwrap()).unwrap();
        let commit = remote.commit(None, &who, &who, "a", &tree, &[]).unwrap();
        let commit = remote.find_object(commit, None).unwrap();
        remote.tag_lightweight("light", &commit, false).unwrap();
        remote.tag("dir/注釈", &commit, &who, "message", false).unwrap();

        let local = Repository::init(dir.join("local")).unwrap();
        // リモートがなければ、どのタグもローカルにしかない
        let mut tags = fetch(local.path());
        assert!(tags.lacks("light"));

        local.remote("origin", dir.join("remote").to_str().unwrap()).unwrap();
        tags.update(fetch(local.path()));
        assert!(tags.has("light") && tags.has("dir/注釈") && tags.lacks("mine"));
        assert_eq!(tags.names.len(), 2);

        // 繋がらないリモートがあれば、見つからないタグは「わからない」とする
        local.remote("broken", dir.join("missing").to_str().unwrap()).unwrap();
        let partial = fetch(local.path());
        assert!(partial.has("light") && !partial.has("mine") && !partial.lacks("mine"));
        // 前に確かめたことは消えない
        tags.update(partial);
        assert!(tags.has("light") && tags.lacks("mine"));

        std::fs::remove_dir_all(&dir).ok();
    }
}
