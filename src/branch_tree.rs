//! 左に並べるブランチとタグの一覧。ローカルとリモートに分け、タグはそれぞれの中の `Tag` に入れて、名前の `/` までが同じものをフォルダにまとめる。

use std::collections::{HashMap, HashSet};

use gpui::SharedString;

use crate::{
    history::{Branch, LabelKind},
    remote_tags::RemoteTags,
};

/// 開け閉めできるまとまり
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Group {
    pub remote: bool,
    /// タグをまとめた `Tag` か、その中のフォルダか
    pub tag: bool,
    /// 中の名前に共通する始まり。`Local`、`Remote`、`Tag` の見出しなら空
    pub path: String,
}

impl Group {
    pub fn contains(&self, branch: &Branch, remote_tags: &RemoteTags) -> bool {
        let tag = branch.kind == LabelKind::Tag;
        let same_side = match branch.kind {
            LabelKind::Tag => !self.remote || remote_tags.has(&branch.name),
            kind => self.remote == (kind == LabelKind::Remote),
        };
        let inside = if self.path.is_empty() {
            tag || !self.tag
        } else {
            tag == self.tag && branch.name.strip_prefix(&*self.path).is_some_and(|rest| rest.starts_with('/'))
        };
        same_side && inside
    }

    /// 初めの状態で開いておくか
    fn starts_open(&self, depth: usize) -> bool {
        if self.tag {
            // 数が多くなりやすく、開いておくとほかのブランチが下へ押し出される
            !self.path.is_empty()
        } else {
            // リモートは数が多くなりやすいので、`origin` などの中のフォルダは閉じておく
            !self.remote || depth < 2
        }
    }
}

#[derive(Debug)]
pub enum Kind {
    Group {
        group: Group,
        count: usize,
        open: bool,
    },
    /// 何番目のブランチかタグか
    Branch(usize),
    /// リモートにだけあるタグ。取得していないので、指しているコミットはわからない
    RemoteTag,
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

/// 一覧の番号と、親のフォルダのぶんを除いた名前。リモートにだけあるタグには番号がない
type Item<'a> = (Option<usize>, &'a str);

/// `query` を空白で区切った語を、すべて名前に含むものだけを並べる。大文字と小文字は区別しない。
/// `toggled` は、初めの状態から開け閉めを変えたもの。
pub fn rows(branches: &[Branch], remote_tags: &RemoteTags, query: &str, toggled: &HashSet<Group>) -> Vec<Row> {
    let query = query.to_lowercase();
    let words: Vec<_> = query.split_whitespace().collect();
    let matches = |name: &str| {
        let name = name.to_lowercase();
        words.iter().all(|word| name.contains(word))
    };
    let of_kind = |kind| -> Vec<Item> {
        let items = (0..).zip(branches).filter(|(_, it)| it.kind == kind && matches(&it.name));
        items.map(|(i, it)| (Some(i), &*it.name)).collect()
    };
    let local_tags = of_kind(LabelKind::Tag);
    let known: HashSet<&str> = local_tags.iter().map(|(_, name)| *name).collect();
    let mut remote_only: Vec<Item> = Vec::new();
    remote_only.extend(remote_tags.names().filter(|it| !known.contains(it) && matches(it)).map(|it| (None, it)));
    let shared_tags = local_tags.iter().copied().filter(|(_, name)| remote_tags.has(name));
    let remote_tags = shared_tags.chain(remote_only).collect();

    let mut tree = Tree { toggled, open_all: !words.is_empty(), rows: Vec::new() };
    for (remote, label, branches, tags) in [
        (false, "Local", of_kind(LabelKind::Local), local_tags),
        (true, "Remote", of_kind(LabelKind::Remote), remote_tags),
    ] {
        let count = branches.len() + tags.len();
        if count == 0 {
            continue;
        }
        let group = Group { remote, tag: false, path: String::new() };
        let Some(index) = tree.push_heading(label, &group, count, None) else { continue };
        tree.push_items(&group, branches, index);
        if !tags.is_empty() {
            tree.push_group("Tag", Group { tag: true, ..group }, tags, Some(index));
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
    /// 見出しやフォルダの行を足す。開いていれば、その行の番号を返す。
    fn push_heading(&mut self, label: &str, group: &Group, count: usize, parent: Option<usize>) -> Option<usize> {
        let depth = parent.map_or(0, |parent| self.rows[parent].depth + 1);
        let open = (self.open_all || group.starts_open(depth)) != self.toggled.contains(group);
        let index = self.rows.len();
        self.rows.push(Row {
            label: label.to_owned().into(),
            depth,
            parent,
            kind: Kind::Group { group: group.clone(), count, open },
        });
        open.then_some(index)
    }

    fn push_group(&mut self, label: &str, group: Group, items: Vec<Item>, parent: Option<usize>) {
        if let Some(index) = self.push_heading(label, &group, items.len(), parent) {
            self.push_items(&group, items, index);
        }
    }

    /// `index` 行目の `group` の中に並べる。
    fn push_items(&mut self, group: &Group, items: Vec<Item>, index: usize) {
        let depth = self.rows[index].depth;
        // 元の並びを保つため、最初に出てきた順に並べる
        let mut folders: Vec<Vec<Item>> = Vec::new();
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
                self.rows.push(Row {
                    label,
                    depth: depth + 1,
                    parent: Some(index),
                    kind: branch.map_or(Kind::RemoteTag, Kind::Branch),
                });
                continue;
            }
            let label = shared_folder(&items);
            let path = if group.path.is_empty() { label.to_owned() } else { format!("{}/{label}", group.path) };
            let items = items.iter().map(|(branch, name)| (*branch, &name[label.len() + 1..])).collect();
            self.push_group(label, Group { path, ..*group }, items, Some(index));
        }
    }
}

/// すべての名前に共通する、いちばん深いフォルダ。フォルダの中にフォルダが 1 つしかないときは、1 行にまとめるため。
fn shared_folder<'a>(items: &[Item<'a>]) -> &'a str {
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

    use super::{LabelKind::*, *};

    fn branches(names: &[(&str, LabelKind)]) -> Vec<Branch> {
        let branch = |&(name, kind): &(&str, LabelKind)| Branch {
            name: name.into(),
            oid: Oid::ZERO_SHA1,
            time: 0,
            kind,
            current: false,
        };
        names.iter().map(branch).collect()
    }

    fn format(rows: &[Row]) -> Vec<String> {
        let line = |row: &Row| {
            let mark = match row.kind {
                Kind::Group { count, open, .. } => format!("{}{count} ", if open { '-' } else { '+' }),
                Kind::Branch(_) => String::new(),
                Kind::RemoteTag => "? ".into(),
            };
            format!("{}{mark}{}", " ".repeat(row.depth), row.label)
        };
        rows.iter().map(line).collect()
    }

    #[test]
    fn groups_branches_by_folder() {
        let branches = branches(&[
            ("fix/a", Local),
            ("origin/dev/me/x", Remote),
            ("main", Local),
            ("origin/main", Remote),
            ("only/one", Local),
            ("fix/b", Local),
            ("fixes", Local),
            ("origin/dev/me/y/z", Remote),
            ("fork/main", Remote),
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
        assert_eq!(format(&rows(&branches, &RemoteTags::default(), "", &toggled)), closed);

        toggled.insert(Group { remote: true, tag: false, path: "origin/dev/me".into() });
        toggled.insert(Group { remote: false, tag: false, path: String::new() });
        let opened = rows(&branches, &RemoteTags::default(), "", &toggled);
        let expected = ["+5 Local", "-4 Remote", " -3 origin", "  -2 dev/me", "   x", "   y/z", "  main", " fork/main"];
        assert_eq!(format(&opened), expected);

        let Kind::Group { group, .. } = &opened[3].kind else { panic!() };
        assert!(
            group.contains(&branches[7], &RemoteTags::default())
                && !group.contains(&branches[3], &RemoteTags::default())
        );
    }

    #[test]
    fn puts_tags_in_both_sides() {
        let branches = branches(&[("main", Local), ("mine", Tag), ("rel/a", Tag), ("rel/b", Tag), ("o/main", Remote)]);
        let tags = RemoteTags::known(&["gone", "rel/a"]);
        let group = |remote, tag, path: &str| Group { remote, tag, path: path.into() };
        let closed = ["-4 Local", " main", " +3 Tag", "-3 Remote", " o/main", " +2 Tag"];
        assert_eq!(format(&rows(&branches, &tags, "", &HashSet::new())), closed);

        let toggled = HashSet::from([group(false, true, ""), group(true, true, "")]);
        let opened = [
            "-4 Local",
            " main",
            " -3 Tag",
            "  mine",
            "  -2 rel",
            "   a",
            "   b",
            "-3 Remote",
            " o/main",
            " -2 Tag",
            "  rel/a",
            "  ? gone",
        ];
        assert_eq!(format(&rows(&branches, &tags, "", &toggled)), opened);
        assert_eq!(format(&rows(&branches, &tags, "GONE", &HashSet::new())), ["-1 Remote", " -1 Tag", "  ? gone"]);

        let holds = |remote, tag, path: &str, index: usize| group(remote, tag, path).contains(&branches[index], &tags);
        // リモートにもあるタグは、両方に含まれる
        assert!(holds(false, false, "", 2) && holds(false, true, "rel", 2) && holds(true, true, "", 2));
        assert!(holds(false, true, "", 1) && !holds(true, false, "", 1));
        assert!(!holds(false, true, "", 0) && !holds(false, false, "rel", 2));
    }

    #[test]
    fn shows_only_matching_branches() {
        let names =
            [("Fix/Login", Local), ("main", Local), ("o/dev/fix-a", Remote), ("o/dev/fix-b", Remote), ("o/x", Remote)];
        let branches = branches(&names);
        let search = |query, toggled: &HashSet<_>| format(&rows(&branches, &RemoteTags::default(), query, toggled));
        // 見つかったものが隠れないように、中のフォルダも開く
        let found = ["-1 Local", " Fix/Login", "-2 Remote", " -2 o/dev", "  fix-a", "  fix-b"];
        assert_eq!(search("fix", &HashSet::new()), found);
        assert_eq!(search(" FIX  dev ", &HashSet::new()), found[2..]);
        assert!(search("fix main", &HashSet::new()).is_empty());
        let toggled = HashSet::from([Group { remote: true, tag: false, path: "o/dev".into() }]);
        assert_eq!(search("dev", &toggled), ["-2 Remote", " +2 o/dev"]);
        assert_eq!(search(" ", &HashSet::new()), search("", &HashSet::new()));
    }

    #[test]
    fn stacks_the_folders_above_the_top() {
        let names = [
            ("main", Local),
            ("o/d/a", Remote),
            ("o/d/b", Remote),
            ("o/d/c", Remote),
            ("o/z", Remote),
            ("p/y", Remote),
        ];
        let toggled = HashSet::from([Group { remote: true, tag: false, path: "o/d".into() }]);
        let rows = rows(&branches(&names), &RemoteTags::default(), "", &toggled);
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
