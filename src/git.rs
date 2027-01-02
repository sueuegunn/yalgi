//! git コマンドの呼び出し。リモートとのやり取りと、作業中の変更の退避に使う。
//!
//! 認証やフックなど、ユーザーの Git の設定をそのまま使えるように、libgit2 ではなくコマンドに任せる。

use std::{
    path::Path,
    process::{Command, Stdio},
};

use git2::Repository;

/// 入力を待って止まったり、Windows で黒い画面を出したりしない git コマンド
pub fn command() -> Command {
    let mut command = Command::new("git");
    command.env("GIT_TERMINAL_PROMPT", "0").env("LANGUAGE", "en").stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Fetch,
    Pull,
    Push,
    Stash,
    Pop,
}

/// 操作を選ぶのに要る、リポジトリの状態
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub remotes: Vec<String>,
    /// チェックアウト中のブランチ。コミットを直接チェックアウトしているか、まだコミットがなければ `None`
    pub branch: Option<String>,
    /// 追跡しているリモートと、そのリモートでのブランチの完全な名前 (`refs/heads/main` など)
    pub upstream: Option<(String, String)>,
    pub stashes: usize,
}

impl Status {
    pub fn read(path: &Path) -> Result<Self, git2::Error> {
        let repo = Repository::discover(path)?;
        let remotes = repo.remotes()?.iter_bytes().map(|name| String::from_utf8_lossy(name).into_owned()).collect();
        let head = repo.head().ok().filter(|head| head.is_branch());
        let branch = head.map(|head| String::from_utf8_lossy(head.shorthand_bytes()).into_owned());
        let config = repo.config()?;
        let upstream = branch.as_ref().and_then(|branch| {
            let get = |key| config.get_string(&format!("branch.{branch}.{key}")).ok();
            Some((get("remote")?, get("merge")?))
        });
        let stashes = repo.reflog("refs/stash").map_or(0, |log| log.len());
        Ok(Self { remotes, branch, upstream, stashes })
    }

    /// 選ばれていないときに使うリモート。追跡しているもの、`origin`、最初のものの順に選ぶ
    pub fn default_remote(&self) -> Option<&str> {
        let tracked = self.upstream.as_ref().map(|(remote, _)| &**remote);
        let has = |name: &&str| self.remotes.iter().any(|remote| remote == name);
        tracked.filter(has).or(Some("origin").filter(has)).or(self.remotes.first().map(|name| &**name))
    }

    pub fn allows(&self, operation: Operation) -> bool {
        match operation {
            Operation::Fetch => !self.remotes.is_empty(),
            Operation::Pull | Operation::Push => !self.remotes.is_empty() && self.branch.is_some(),
            Operation::Stash => true,
            Operation::Pop => self.stashes > 0,
        }
    }

    fn args(&self, operation: Operation, remote: &str) -> Vec<String> {
        let own = format!("refs/heads/{}", self.branch.as_deref().unwrap_or_default());
        let args: &[&str] = match operation {
            Operation::Fetch => &["fetch", "--", remote],
            Operation::Pull => {
                let tracked = self.upstream.as_ref().filter(|(name, _)| name == remote).map(|(_, branch)| &**branch);
                // 枝分かれしていたら、マージせずに失敗させる
                &["pull", "--ff-only", "--", remote, tracked.unwrap_or(&own)]
            }
            // 別の名前のブランチを追跡していても、そこへは送らない。`main` から作ったブランチを `main` へ送る事故を防ぐ
            Operation::Push if self.upstream.is_some() => &["push", "--", remote, &format!("{own}:{own}")],
            Operation::Push => &["push", "--set-upstream", "--", remote, &format!("{own}:{own}")],
            Operation::Stash => &["stash", "push", "--include-untracked"],
            Operation::Pop => &["stash", "pop"],
        };
        args.iter().map(|arg| arg.to_string()).collect()
    }
}

/// 実行して、画面に出す結果を返す。`branch` は、画面に出ていたチェックアウト中のブランチ。時間がかかるので裏で呼ぶ。
pub fn run(path: &Path, operation: Operation, remote: &str, branch: Option<&str>) -> Result<String, String> {
    let status = Status::read(path).map_err(|error| error.message().to_owned())?;
    // 外で切り替えられた直後に、思っていたのと違うブランチを動かさない
    if matches!(operation, Operation::Pull | Operation::Push) && status.branch.as_deref() != branch {
        return Err("The checked-out branch has changed. Check it and try again.".into());
    }
    let output = command().arg("-C").arg(path).args(status.args(operation, remote)).output();
    let output = output.map_err(|error| format!("Could not run git: {error}"))?;
    let text = [&output.stderr, &output.stdout].map(|text| String::from_utf8_lossy(text).trim().to_owned());
    if !output.status.success() {
        let text = text.join("\n").trim().to_owned();
        return Err(if text.is_empty() { format!("git failed ({})", output.status) } else { text });
    }
    let says = |words: &str| text.iter().any(|text| text.contains(words));
    Ok(match operation {
        Operation::Fetch => format!("Fetched from {remote}"),
        Operation::Pull if says("Already up to date") => "Already up to date".into(),
        Operation::Pull => format!("Pulled from {remote}"),
        Operation::Push if says("Everything up-to-date") => "Everything up to date".into(),
        Operation::Push => format!("Pushed to {remote}"),
        Operation::Stash if says("No local changes") => "No local changes to stash".into(),
        Operation::Stash => "Stashed local changes".into(),
        Operation::Pop => "Restored the latest stash".into(),
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{Operation::*, *};

    fn git(dir: &Path, args: &[&str]) {
        let output = command().arg("-C").arg(dir).args(args).output().unwrap();
        assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
    }

    fn clone(root: &Path, name: &str) -> std::path::PathBuf {
        git(root, &["clone", "-q", "remote", name]);
        let dir = root.join(name);
        for (key, value) in [("user.name", "a"), ("user.email", "a@example.com"), ("commit.gpgsign", "false")] {
            git(&dir, &["config", key, value]);
        }
        dir
    }

    fn commit(dir: &Path, file: &str) {
        fs::write(dir.join(file), file).unwrap();
        git(dir, &["add", "."]);
        git(dir, &["commit", "-q", "-m", file]);
    }

    #[test]
    fn exchanges_commits_and_stashes_changes() {
        let root = std::env::temp_dir().join(format!("yalgi-git-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        git(&root, &["init", "-q", "--bare", "remote"]);
        git(&root.join("remote"), &["symbolic-ref", "HEAD", "refs/heads/main"]);
        let (one, two) = (clone(&root, "one"), clone(&root, "two"));
        git(&one, &["symbolic-ref", "HEAD", "refs/heads/main"]);
        assert_eq!(Status::read(&one).unwrap().branch, None);
        commit(&one, "a");

        // 初めての push で、追跡するブランチも決まる
        git(&one, &["config", "--remove-section", "branch.main"]);
        assert_eq!(Status::read(&one).unwrap().upstream, None);
        assert_eq!(run(&one, Push, "origin", Some("main")).unwrap(), "Pushed to origin");
        let status = Status::read(&one).unwrap();
        assert_eq!(status.upstream, Some(("origin".into(), "refs/heads/main".into())));
        assert_eq!(run(&one, Push, "origin", Some("main")).unwrap(), "Everything up to date");

        git(&two, &["fetch", "-q"]);
        git(&two, &["checkout", "-q", "-B", "main", "origin/main"]);
        commit(&one, "b");
        run(&one, Push, "origin", Some("main")).unwrap();
        assert_eq!(run(&two, Fetch, "origin", None).unwrap(), "Fetched from origin");
        assert!(!two.join("b").exists());
        assert!(run(&two, Pull, "origin", Some("other")).is_err());
        assert!(!two.join("b").exists());
        assert_eq!(run(&two, Pull, "origin", Some("main")).unwrap(), "Pulled from origin");
        assert!(two.join("b").exists());
        assert_eq!(run(&two, Pull, "origin", Some("main")).unwrap(), "Already up to date");

        // 枝分かれしたら、どちらも失敗して何も変えない
        commit(&one, "c");
        run(&one, Push, "origin", Some("main")).unwrap();
        commit(&two, "d");
        assert!(run(&two, Push, "origin", Some("main")).is_err());
        assert!(run(&two, Pull, "origin", Some("main")).is_err());
        assert!(!two.join("c").exists() && two.join("d").exists());

        // まだ追加していないファイルも退避する
        assert_eq!(run(&one, Stash, "", None).unwrap(), "No local changes to stash");
        fs::write(one.join("a"), "changed").unwrap();
        fs::write(one.join("new"), "new").unwrap();
        assert_eq!(run(&one, Stash, "", None).unwrap(), "Stashed local changes");
        assert!(!one.join("new").exists());
        assert_eq!(Status::read(&one).unwrap().stashes, 1);
        assert_eq!(run(&one, Pop, "", None).unwrap(), "Restored the latest stash");
        assert_eq!(fs::read_to_string(one.join("a")).unwrap(), "changed");
        assert!(one.join("new").exists());
        assert_eq!(Status::read(&one).unwrap().stashes, 0);

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn chooses_remote_and_branch() {
        let mut status = Status {
            remotes: vec!["fork".into(), "origin".into()],
            branch: Some("work".into()),
            upstream: Some(("fork".into(), "refs/heads/main".into())),
            stashes: 0,
        };
        assert_eq!(status.default_remote(), Some("fork"));
        assert_eq!(status.args(Pull, "fork").last().unwrap(), "refs/heads/main");
        assert_eq!(status.args(Pull, "origin").last().unwrap(), "refs/heads/work");
        assert_eq!(status.args(Push, "fork"), ["push", "--", "fork", "refs/heads/work:refs/heads/work"]);
        status.upstream = None;
        assert_eq!(status.default_remote(), Some("origin"));
        assert!(status.allows(Push) && !status.allows(Pop));
        status.branch = None;
        assert!(status.allows(Fetch) && !status.allows(Push) && !status.allows(Pull));
        status.remotes.clear();
        assert!(!status.allows(Fetch) && status.allows(Stash));
        assert_eq!(status.default_remote(), None);
    }
}
