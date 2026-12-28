//! 履歴の読み込み。全コミットについて持つのは ID と親子関係だけで、
//! 件名や作者は表示するときに読む。

use std::{collections::HashMap, path::Path};

use git2::{Oid, Repository, Sort};

use crate::graph::{Graph, MISSING_PARENT, Parents};

#[derive(Default)]
pub struct History {
    pub oids: Vec<Oid>,
    pub graph: Graph,
    pub refs: HashMap<Oid, Vec<String>>,
}

#[derive(Clone, Debug)]
pub struct CommitInfo {
    pub summary: String,
    pub author: String,
    pub date: String,
}

pub fn load(path: &Path) -> Result<History, git2::Error> {
    let repo = Repository::discover(path)?;
    let mut refs: HashMap<Oid, Vec<String>> = HashMap::new();
    let mut walk = repo.revwalk()?;
    walk.set_sorting(Sort::TOPOLOGICAL | Sort::TIME)?;

    for reference in repo.references()?.flatten() {
        let is_shown = reference.is_branch() || reference.is_remote() || reference.is_tag();
        if !is_shown {
            continue;
        }
        // blob を指すタグなど、コミットに辿り着かない参照は飛ばす
        let Ok(commit) = reference.peel_to_commit() else {
            continue;
        };
        walk.push(commit.id())?;
        let name = String::from_utf8_lossy(reference.shorthand_bytes()).into_owned();
        refs.entry(commit.id()).or_default().push(name);
    }
    // コミットがまだないリポジトリでは HEAD を解決できない
    if let Ok(head) = repo.head().and_then(|head| head.peel_to_commit()) {
        walk.push(head.id())?;
        refs.entry(head.id()).or_default().insert(0, "HEAD".into());
    }

    let mut oids = walk.collect::<Result<Vec<_>, _>>()?;
    oids.shrink_to_fit();
    let row_of: HashMap<Oid, u32> = oids
        .iter()
        .zip(0u32..)
        .map(|(oid, row)| (*oid, row))
        .collect();
    let mut parents = Parents::default();
    for oid in &oids {
        let commit = repo.find_commit(*oid)?;
        parents.push(
            commit
                .parent_ids()
                .map(|id| row_of.get(&id).copied().unwrap_or(MISSING_PARENT)),
        );
    }
    Ok(History {
        oids,
        graph: Graph::new(parents),
        refs,
    })
}

pub fn commit_info(repo: &Repository, oid: Oid) -> Result<CommitInfo, git2::Error> {
    let commit = repo.find_commit(oid)?;
    let message = String::from_utf8_lossy(commit.message_bytes());
    let author = commit.author();
    let time = author.when();
    Ok(CommitInfo {
        summary: message
            .trim_start()
            .lines()
            .next()
            .unwrap_or_default()
            .to_owned(),
        author: String::from_utf8_lossy(author.name_bytes()).into_owned(),
        date: format_date(time.seconds() + i64::from(time.offset_minutes()) * 60),
    })
}

/// UNIX 秒を `YYYY-MM-DD HH:MM` にする。
fn format_date(seconds: i64) -> String {
    let minutes = seconds.div_euclid(60);
    let (days, minute) = (minutes.div_euclid(1440), minutes.rem_euclid(1440));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        minute / 60,
        minute % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(format_date(0), "1970-01-01 00:00");
        assert_eq!(format_date(951_782_400), "2000-02-29 00:00");
        assert_eq!(format_date(-60), "1969-12-31 23:59");
    }

    #[test]
    fn loads_merge_and_empty_repository() {
        let dir = std::env::temp_dir().join(format!("yalgi-test-{}", std::process::id()));
        let repo = Repository::init(&dir).unwrap();
        assert_eq!(load(&dir).unwrap().oids.len(), 0);

        let tree = repo
            .find_tree(repo.treebuilder(None).unwrap().write().unwrap())
            .unwrap();
        let commit = |time: i64, message: &str, parents: &[&git2::Commit]| {
            let who =
                git2::Signature::new("山田", "a@example.com", &git2::Time::new(time, 540)).unwrap();
            repo.find_commit(
                repo.commit(None, &who, &who, message, &tree, parents)
                    .unwrap(),
            )
            .unwrap()
        };
        let base = commit(0, "base", &[]);
        let left = commit(60, "left", &[&base]);
        let right = commit(120, "right", &[&base]);
        let merge = commit(180, "日本語の件名\n\n本文", &[&left, &right]);
        repo.reference("refs/heads/work", merge.id(), true, "")
            .unwrap();

        let history = load(&dir).unwrap();
        assert_eq!(history.oids.first(), Some(&merge.id()));
        assert_eq!(history.oids.last(), Some(&base.id()));
        assert_eq!(history.graph.len(), 4);
        assert_eq!(history.graph.rows(0..1)[0].outgoing.len(), 2);
        assert_eq!(history.refs[&merge.id()], ["work"]);
        let info = commit_info(&repo, merge.id()).unwrap();
        assert_eq!(
            (&*info.summary, &*info.author, &*info.date),
            ("日本語の件名", "山田", "1970-01-01 09:03")
        );

        std::fs::remove_dir_all(&dir).ok();
    }
}
