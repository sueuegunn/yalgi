//! 左に並べるブランチの一覧。ローカルとリモートに分け、名前の `/` までが同じものをフォルダにまとめる。

use std::collections::{HashMap, HashSet};

use gpui::SharedString;

use crate::history::Branch;

/// 開け閉めできるまとまり
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Group {
    pub remote: bool,
    /// 中のブランチに共通する、名前の始まり。`Local` と `Remote` の見出しなら空
    pub path: String,
}

impl Group {
    pub fn contains(&self, branch: &Branch) -> bool {
        self.remote == branch.remote
            && (self.path.is_empty() || branch.name.strip_prefix(&*self.path).is_some_and(|rest| rest.starts_with('/')))
    }
}

#[derive(Debug)]
pub enum Kind {
    Group {
        group: Group,
        count: usize,
        open: bool,
    },
    /// 何番目のブランチか
    Branch(usize),
}

#[derive(Debug)]
pub struct Row {
    /// 親のフォルダに書いてあるぶんを除いた名前
    pub label: SharedString,
    pub depth: usize,
    /// 親のフォルダの行
    pub parent: Option<usize>,
    pub kind: Kind,
}

/// `query` を空白で区切った語を、すべて名前に含むブランチだけを並べる。大文字と小文字は区別しない。
/// `toggled` は、初めの状態から開け閉めを変えたもの。
pub fn rows(branches: &[Branch], query: &str, toggled: &HashSet<Group>) -> Vec<Row> {
    let query = query.to_lowercase();
    let words: Vec<_> = query.split_whitespace().collect();
    let matches = |branch: &Branch| {
        let name = branch.name.to_lowercase();
        words.iter().all(|word| name.contains(word))
    };
    let mut tree = Tree { toggled, open_all: !words.is_empty(), rows: Vec::new() };
    for (remote, label) in [(false, "Local"), (true, "Remote")] {
        let items: Vec<_> = (0..)
            .zip(branches)
            .filter(|(_, it)| it.remote == remote && matches(it))
            .map(|(i, it)| (i, &*it.name))
            .collect();
        if !items.is_empty() {
            tree.push_group(label, Group { remote, path: String::new() }, items, None);
        }
    }
    tree.rows
}

struct Tree<'a> {
    toggled: &'a HashSet<Group>,
    /// 初めの状態で、すべてのフォルダを開いておくか
    open_all: bool,
    rows: Vec<Row>,
}

impl Tree<'_> {
    /// `items` は、ブランチの番号と、`group` のぶんを除いた名前。
    fn push_group(&mut self, label: &str, group: Group, items: Vec<(usize, &str)>, parent: Option<usize>) {
        let depth = parent.map_or(0, |parent| self.rows[parent].depth + 1);
        // リモートは数が多くなりやすいので、`origin` などの中のフォルダは閉じておく
        let open = (self.open_all || !group.remote || depth < 2) != self.toggled.contains(&group);
        let index = self.rows.len();
        self.rows.push(Row {
            label: label.to_owned().into(),
            depth,
            parent,
            kind: Kind::Group { group: group.clone(), count: items.len(), open },
        });
        if !open {
            return;
        }
        // 元の並びを保つため、最初に出てきた順に並べる
        let mut folders: Vec<Vec<(usize, &str)>> = Vec::new();
        let mut known = HashMap::new();
        for item in items {
            match item.1.split_once('/') {
                Some((folder, _)) => {
                    let at = *known.entry(folder).or_insert(folders.len());
                    if at == folders.len() {
                        folders.push(Vec::new());
                    }
                    folders[at].push(item);
                }
                None => folders.push(vec![item]),
            }
        }
        for items in folders {
            // 1 つだけならフォルダにせず、`/` の入った名前のまま並べる
            if let [(branch, name)] = items[..] {
                let label = name.to_owned().into();
                self.rows.push(Row { label, depth: depth + 1, parent: Some(index), kind: Kind::Branch(branch) });
                continue;
            }
            let label = shared_folder(&items);
            let path = if group.path.is_empty() { label.to_owned() } else { format!("{}/{label}", group.path) };
            let items = items.iter().map(|(branch, name)| (*branch, &name[label.len() + 1..])).collect();
            self.push_group(label, Group { remote: group.remote, path }, items, Some(index));
        }
    }
}

/// すべての名前に共通する、いちばん深いフォルダ。フォルダの中にフォルダが 1 つしかないときは、1 行にまとめるため。
fn shared_folder<'a>(items: &[(usize, &'a str)]) -> &'a str {
    let first = items[0].1;
    let is_shared = |end: &usize| items.iter().all(|(_, name)| name.starts_with(&first[..end + 1]));
    let end = first.match_indices('/').map(|(end, _)| end).take_while(is_shared).last();
    &first[..end.unwrap_or(0)]
}

/// `top` 行目までスクロールしたとき、上から順に並べる行。
///
/// 開いたフォルダの途中にいる間は、そこまでのフォルダの行を、上端に積み重ねて残す。
pub fn visible(rows: &[Row], top: usize, count: usize) -> Vec<usize> {
    let mut stacking = true;
    (0..count)
        .zip(top..rows.len())
        .map(|(line, index)| {
            stacking &= rows[index].depth > line;
            if stacking { ancestor(rows, index, line) } else { index }
        })
        .collect()
}

/// `index` 行目を含む、深さ `depth` のフォルダの行
fn ancestor(rows: &[Row], mut index: usize, depth: usize) -> usize {
    while let Some(parent) = rows[index].parent.filter(|_| rows[index].depth > depth) {
        index = parent;
    }
    index
}

#[cfg(test)]
mod tests {
    use git2::Oid;

    use super::*;

    fn branches(names: &[(&str, bool)]) -> Vec<Branch> {
        let branch = |&(name, remote): &(&str, bool)| Branch {
            name: name.into(),
            oid: Oid::ZERO_SHA1,
            time: 0,
            remote,
            current: false,
        };
        names.iter().map(branch).collect()
    }

    fn format(rows: &[Row]) -> Vec<String> {
        let line = |row: &Row| {
            let mark = match row.kind {
                Kind::Group { count, open, .. } => format!("{}{count} ", if open { '-' } else { '+' }),
                Kind::Branch(_) => String::new(),
            };
            format!("{}{mark}{}", " ".repeat(row.depth), row.label)
        };
        rows.iter().map(line).collect()
    }

    #[test]
    fn groups_branches_by_folder() {
        let branches = branches(&[
            ("fix/a", false),
            ("origin/dev/me/x", true),
            ("main", false),
            ("origin/main", true),
            ("only/one", false),
            ("fix/b", false),
            ("fixes", false),
            ("origin/dev/me/y/z", true),
            ("fork/main", true),
        ]);
        let mut toggled = HashSet::new();
        let closed = [
            "-5 Local",
            " -2 fix",
            "  a",
            "  b",
            " main",
            " only/one",
            " fixes", //
            "-4 Remote",
            " -3 origin",
            "  +2 dev/me",
            "  main",
            " fork/main",
        ];
        assert_eq!(format(&rows(&branches, "", &toggled)), closed);

        toggled.insert(Group { remote: true, path: "origin/dev/me".into() });
        toggled.insert(Group { remote: false, path: String::new() });
        let opened = rows(&branches, "", &toggled);
        let expected = ["+5 Local", "-4 Remote", " -3 origin", "  -2 dev/me", "   x", "   y/z", "  main", " fork/main"];
        assert_eq!(format(&opened), expected);

        let Kind::Group { group, .. } = &opened[3].kind else { panic!() };
        assert!(group.contains(&branches[7]) && !group.contains(&branches[3]));
    }

    #[test]
    fn shows_only_matching_branches() {
        let names =
            [("Fix/Login", false), ("main", false), ("o/dev/fix-a", true), ("o/dev/fix-b", true), ("o/x", true)];
        let branches = branches(&names);
        let search = |query, toggled: &HashSet<_>| format(&rows(&branches, query, toggled));
        // 見つかったものが隠れないように、中のフォルダも開く
        let found = ["-1 Local", " Fix/Login", "-2 Remote", " -2 o/dev", "  fix-a", "  fix-b"];
        assert_eq!(search("fix", &HashSet::new()), found);
        assert_eq!(search(" FIX  dev ", &HashSet::new()), found[2..]);
        assert!(search("fix main", &HashSet::new()).is_empty());
        let toggled = HashSet::from([Group { remote: true, path: "o/dev".into() }]);
        assert_eq!(search("dev", &toggled), ["-2 Remote", " +2 o/dev"]);
        assert_eq!(search(" ", &HashSet::new()), search("", &HashSet::new()));
    }

    #[test]
    fn stacks_the_folders_above_the_top() {
        let names = [("main", false), ("o/d/a", true), ("o/d/b", true), ("o/d/c", true), ("o/z", true), ("p/y", true)];
        let toggled = HashSet::from([Group { remote: true, path: "o/d".into() }]);
        let rows = rows(&branches(&names), "", &toggled);
        // 0 Local, 1 main, 2 Remote, 3 o, 4 d, 5 a, 6 b, 7 c, 8 z, 9 p/y
        assert_eq!(visible(&rows, 0, 4), [0, 1, 2, 3]);
        assert_eq!(visible(&rows, 2, 5), [2, 3, 4, 5, 6]);
        assert_eq!(visible(&rows, 3, 5), [2, 3, 4, 6, 7]);
        assert_eq!(visible(&rows, 4, 5), [2, 3, 4, 7, 8]);
        // フォルダを抜けたら、その段は次の行に譲る
        assert_eq!(visible(&rows, 6, 5), [2, 3, 8, 9]);
        assert_eq!(visible(&rows, 8, 5), [2, 9]);
        assert!(visible(&rows, 12, 5).is_empty());
    }
}
