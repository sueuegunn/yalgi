//! 履歴の読み込み。
//!
//! Git のコミットは親しか指していないため、各ブランチの先端から日時の新しい順に
//! 親をたどり、見つけたぶんから少しずつ渡す。全コミットについて持つのは
//! ID・親・日時だけで、件名や作者は表示するときに読む。

use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap, HashSet},
    hash::{BuildHasherDefault, Hasher},
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use git2::{ErrorCode, ObjectType, Odb, Oid, ReferenceType, Repository};

use crate::graph::{CHUNK_ROWS, Chunk, ChunkBuilder, MISSING_PARENT, row_count};

/// 読み込んだぶんを画面へ渡す間隔
const EMIT_INTERVAL: Duration = Duration::from_millis(100);

/// ブランチやタグなど、コミットを指す名前
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Refs {
    /// コミットごとの名前。すべてのコミットは、このどれかから辿り着ける
    pub labels: HashMap<Oid, Vec<Label>>,
    /// ローカルとリモートのブランチと、タグ。最近コミットされた順
    pub branches: Arc<[Branch]>,
    shallow: HashSet<Oid>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LabelKind {
    /// ブランチを介さずにコミットを直接チェックアウトしているときの `HEAD`
    Head,
    Local,
    Remote,
    Tag,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Label {
    pub name: String,
    pub kind: LabelKind,
    /// ローカルブランチと同じコミットにあるので、1 つにまとめたリモートブランチの名前
    pub remote: Option<String>,
    /// いまチェックアウトしているか
    pub current: bool,
}

impl Label {
    fn new(name: String, kind: LabelKind) -> Self {
        Self { name, kind, remote: None, current: false }
    }

    /// まとめたリモートブランチも含めて、`name` を指すか
    pub fn is(&self, name: &str) -> bool {
        self.name == name || self.remote.as_deref() == Some(name)
    }

    /// `target` の指す名前か。まとめたリモートブランチも含める
    pub fn matches(&self, target: &RefName) -> bool {
        (self.kind == LabelKind::Tag) == target.tag && self.is(&target.name)
    }
}

/// 選んでいる名前。同じ名前のブランチとタグがあっても取り違えないように、種類も持つ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefName {
    pub name: String,
    pub tag: bool,
}

/// 左の一覧に並べる、ブランチかタグ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    pub name: String,
    pub oid: Oid,
    pub time: i64,
    pub kind: LabelKind,
    pub current: bool,
}

impl Branch {
    pub fn ref_name(&self) -> RefName {
        RefName { name: self.name.clone(), tag: self.kind == LabelKind::Tag }
    }
}

pub enum Event {
    Refs(Refs),
    /// 末尾に追加する行
    Append(Vec<Arc<Chunk>>),
    /// 並べ直した全行。日時の狂ったコミットがあったときだけ最後に届く
    Replace(Vec<Arc<Chunk>>),
    Finished,
}

/// 受け手がいなくなったときは `false` を返す。
type Emit<'a> = &'a mut dyn FnMut(Event) -> bool;

#[derive(Default)]
pub struct History {
    pub chunks: Vec<Arc<Chunk>>,
    pub refs: Refs,
}

impl History {
    pub fn len(&self) -> usize {
        row_count(&self.chunks)
    }

    pub fn oid(&self, row: usize) -> Oid {
        self.chunks[row / CHUNK_ROWS].oids[row % CHUNK_ROWS]
    }

    pub fn time(&self, row: usize) -> i64 {
        self.chunks[row / CHUNK_ROWS].times[row % CHUNK_ROWS]
    }

    pub fn row_of(&self, oid: Oid) -> Option<usize> {
        self.chunks.iter().flat_map(|chunk| &chunk.oids).position(|it| *it == oid)
    }
}

#[derive(Clone, Debug)]
pub struct CommitInfo {
    pub summary: String,
    pub author: String,
    pub email: String,
    pub committer: String,
    pub author_time: i64,
}

pub fn commit_info(repo: &Repository, oid: Oid) -> Result<CommitInfo, git2::Error> {
    let commit = repo.find_commit(oid)?;
    let message = String::from_utf8_lossy(commit.message_bytes());
    let (author, committer) = (commit.author(), commit.committer());
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    Ok(CommitInfo {
        summary: message.trim_start().lines().next().unwrap_or_default().to_owned(),
        author: text(author.name_bytes()),
        email: text(author.email_bytes()),
        committer: text(committer.name_bytes()),
        author_time: author.when().seconds(),
    })
}

pub fn load(path: &Path, emit: Emit) -> Result<(), git2::Error> {
    let repo = Repository::discover(path)?;
    let refs = read_refs(&repo)?;
    if !emit(Event::Refs(refs.clone())) {
        return Ok(());
    }
    walk_repo(&repo, &refs, emit)
}

pub struct Update {
    pub refs: Refs,
    /// 新しい全行。コミットの顔ぶれが変わっていなければ `None`
    pub chunks: Option<Vec<Arc<Chunk>>>,
}

/// `known` を読んだときから変わったものを返す。何も変わっていなければ `None`。
pub fn check_update(path: &Path, known: &Refs) -> Result<Option<Update>, git2::Error> {
    let repo = Repository::discover(path)?;
    let refs = read_refs(&repo)?;
    if refs == *known {
        return Ok(None);
    }
    let same_tips =
        refs.labels.len() == known.labels.len() && refs.labels.keys().all(|it| known.labels.contains_key(it));
    if same_tips && refs.shallow == known.shallow {
        return Ok(Some(Update { refs, chunks: None }));
    }
    let mut all = Vec::new();
    walk_repo(&repo, &refs, &mut |event| {
        match event {
            Event::Append(chunks) => all.extend(chunks),
            Event::Replace(chunks) => all = chunks,
            Event::Refs(_) | Event::Finished => {}
        }
        true
    })?;
    Ok(Some(Update { refs, chunks: Some(all) }))
}

fn walk_repo(repo: &Repository, refs: &Refs, emit: Emit) -> Result<(), git2::Error> {
    let odb = repo.odb()?;
    // 同じ日時のコミットの並びが、読むたびに変わらないようにする
    let mut tips: Vec<Oid> = refs.labels.keys().copied().collect();
    tips.sort();
    walk(&tips, |oid| read_header(&odb, &refs.shallow, oid), emit)
}

fn read_refs(repo: &Repository) -> Result<Refs, git2::Error> {
    let mut refs = Refs { shallow: read_shallow(repo), ..Default::default() };
    let mut branches = Vec::new();
    // コミットがまだないリポジトリでは HEAD を解決できない
    let head = repo.head().ok();
    // ブランチをチェックアウトしているなら、そのブランチの名前を目立たせるので `HEAD` は要らない
    let detached = head.as_ref().filter(|head| !head.is_branch());
    if let Some(commit) = detached.and_then(|head| head.peel_to_commit().ok()) {
        let label = Label { current: true, ..Label::new("HEAD".into(), LabelKind::Head) };
        refs.labels.entry(commit.id()).or_default().push(label);
    }
    for reference in repo.references()?.flatten() {
        if !(reference.is_branch() || reference.is_remote() || reference.is_tag()) {
            continue;
        }
        // blob を指すタグなど、コミットに辿り着かない参照は飛ばす
        let Ok(commit) = reference.peel_to_commit() else { continue };
        let name = String::from_utf8_lossy(reference.shorthand_bytes()).into_owned();
        let current = head.as_ref().is_some_and(|head| head.name_bytes() == reference.name_bytes());
        // `origin/HEAD` は、既定のブランチを指しているだけなので除く
        let is_alias = reference.is_remote() && reference.kind() == Some(ReferenceType::Symbolic);
        let kind = match () {
            _ if reference.is_branch() => LabelKind::Local,
            _ if reference.is_remote() => LabelKind::Remote,
            _ => LabelKind::Tag,
        };
        if !is_alias {
            branches.push(Branch {
                name: name.clone(),
                oid: commit.id(),
                time: commit.time().seconds(),
                kind,
                current,
            });
        }
        let labels = refs.labels.entry(commit.id()).or_default();
        // 入りきらない名前は隠れるので、チェックアウト中のブランチを先頭に置く
        let index = if current { 0 } else { labels.len() };
        labels.insert(index, Label { current, ..Label::new(name, kind) });
    }
    refs.labels.values_mut().for_each(|labels| merge_remotes(labels, |name| remote_name(repo, name)));
    branches.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| a.name.cmp(&b.name)));
    refs.branches = branches.into();
    Ok(refs)
}

/// ローカルブランチに対応する、リモートブランチの名前。別の名前のブランチを追跡しているときは、対応するとはみなさない。
fn remote_name(repo: &Repository, branch: &str) -> String {
    let upstream = repo.branch_upstream_name(&format!("refs/heads/{branch}")).ok();
    upstream
        .and_then(|name| Some(std::str::from_utf8(&name).ok()?.strip_prefix("refs/remotes/")?.to_owned()))
        .filter(|name| name.strip_suffix(branch).is_some_and(|remote| remote.ends_with('/')))
        .unwrap_or_else(|| format!("origin/{branch}"))
}

/// 同じコミットにあるローカルブランチとリモートブランチを、1 つにまとめる。
fn merge_remotes(labels: &mut Vec<Label>, remote_name: impl Fn(&str) -> String) {
    // 片方しかないコミットがほとんどなので、設定を読む前に除く
    let has = |labels: &[Label], kind| labels.iter().any(|label| label.kind == kind);
    if !has(labels, LabelKind::Local) || !has(labels, LabelKind::Remote) {
        return;
    }
    let locals: Vec<_> = labels.iter().filter(|it| it.kind == LabelKind::Local).map(|it| it.name.clone()).collect();
    for local in locals {
        let remote = remote_name(&local);
        let Some(index) = labels.iter().position(|it| it.kind == LabelKind::Remote && it.name == remote) else {
            continue;
        };
        labels.remove(index);
        if let Some(label) = labels.iter_mut().find(|it| it.kind == LabelKind::Local && it.name == local) {
            label.remote = Some(remote);
        }
    }
}

/// shallow clone の境界。ここから先の親は `git log` と同じく無いものとして扱う。
fn read_shallow(repo: &Repository) -> HashSet<Oid> {
    std::fs::read_to_string(repo.commondir().join("shallow"))
        .map(|text| text.lines().filter_map(|line| Oid::from_str(line.trim()).ok()).collect())
        .unwrap_or_default()
}

struct Header {
    time: i64,
    parents: Vec<Oid>,
}

fn read_header(odb: &Odb, shallow: &HashSet<Oid>, oid: Oid) -> Result<Option<Header>, git2::Error> {
    let object = match odb.read(oid) {
        Ok(object) => object,
        Err(error) if error.code() == ErrorCode::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if object.kind() != ObjectType::Commit {
        return Err(git2::Error::from_str(&format!("{oid} is not a commit")));
    }
    let mut header = parse_header(object.data());
    if shallow.contains(&oid) {
        header.parents.clear();
    }
    Ok(Some(header))
}

fn parse_header(data: &[u8]) -> Header {
    let mut header = Header { time: 0, parents: Vec::new() };
    for line in data.split(|byte| *byte == b'\n').take_while(|line| !line.is_empty()) {
        if let Some(hex) = line.strip_prefix(b"parent ") {
            header.parents.extend(std::str::from_utf8(hex).ok().and_then(|hex| Oid::from_str(hex).ok()));
        } else if let Some(committer) = line.strip_prefix(b"committer ") {
            // "名前 <メール> 秒 時差"
            header.time = committer
                .rsplit(|byte| *byte == b' ')
                .nth(1)
                .and_then(|time| std::str::from_utf8(time).ok()?.parse().ok())
                .unwrap_or(0);
            break;
        }
    }
    header
}

/// 日時の新しい順に取り出される、親をまだたどっていないコミット。
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Pending {
    time: i64,
    id: Reverse<u32>,
    oid: Oid,
    parents: Vec<Oid>,
}

/// 子より先に出てしまった親への線。`index` は何番目の親か。
struct LateLink {
    child: u32,
    index: usize,
    parent: u32,
}

/// Oid はもともと一様なので、先頭 8 バイトをそのままハッシュ値にする。
#[derive(Default)]
struct OidHasher(u64);

impl Hasher for OidHasher {
    fn write(&mut self, bytes: &[u8]) {
        if let Some(head) = bytes.first_chunk() {
            self.0 = u64::from_ne_bytes(*head);
        }
    }

    fn write_usize(&mut self, _: usize) {}

    fn finish(&self) -> u64 {
        self.0
    }
}

/// 先端から順に親をたどる。
///
/// 日時の順に出すだけでは、時計の狂った環境で作られた親が子より先に出ることがある。
/// 途中ではその線を省いて表示を続け、たどり終えてから全体を並べ直す。
fn walk(
    tips: &[Oid],
    mut read: impl FnMut(Oid) -> Result<Option<Header>, git2::Error>,
    emit: Emit,
) -> Result<(), git2::Error> {
    let mut ids: HashMap<Oid, u32, BuildHasherDefault<OidHasher>> = HashMap::default();
    // id ごとに、もう行として出したか
    let mut shown: Vec<bool> = Vec::new();
    let mut heap = BinaryHeap::new();
    let mut discover = |oid: Oid, heap: &mut BinaryHeap<Pending>, shown: &mut Vec<bool>| {
        if let Some(id) = ids.get(&oid) {
            return Ok(*id);
        }
        let id = match read(oid)? {
            Some(Header { time, parents }) => {
                let id = shown.len() as u32;
                shown.push(false);
                heap.push(Pending { time, id: Reverse(id), oid, parents });
                id
            }
            None => MISSING_PARENT,
        };
        ids.insert(oid, id);
        Ok::<_, git2::Error>(id)
    };
    for tip in tips {
        discover(*tip, &mut heap, &mut shown)?;
    }

    let mut builder = ChunkBuilder::default();
    let mut all = Vec::new();
    let mut emitted = 0;
    let mut last_emit = Instant::now();
    let mut late_links = Vec::new();
    let mut parent_ids = Vec::new();
    while let Some(Pending { time, id: Reverse(id), oid, parents }) = heap.pop() {
        shown[id as usize] = true;
        parent_ids.clear();
        for (index, parent) in parents.into_iter().enumerate() {
            let parent = discover(parent, &mut heap, &mut shown)?;
            if parent != MISSING_PARENT && shown[parent as usize] {
                late_links.push(LateLink { child: id, index, parent });
            } else {
                parent_ids.push(parent);
            }
        }
        if let Some(chunk) = builder.push(oid, time, id, &parent_ids) {
            all.push(chunk);
            // 最初の画面はすぐに出し、あとは間隔を空けてまとめる
            if emitted == 0 || last_emit.elapsed() >= EMIT_INTERVAL {
                if !emit(Event::Append(all[emitted..].to_vec())) {
                    return Ok(());
                }
                emitted = all.len();
                last_emit = Instant::now();
            }
        }
    }
    all.extend(builder.finish());
    if emitted < all.len() && !emit(Event::Append(all[emitted..].to_vec())) {
        return Ok(());
    }
    drop(ids);
    if !late_links.is_empty() && !emit(Event::Replace(sort_topologically(&all, &late_links))) {
        return Ok(());
    }
    emit(Event::Finished);
    Ok(())
}

/// 必ず子が親より先に来るように並べ直す。その範囲では日時の新しい順を保つ。
fn sort_topologically(chunks: &[Arc<Chunk>], late_links: &[LateLink]) -> Vec<Arc<Chunk>> {
    let count = row_count(chunks);
    let mut late: HashMap<u32, Vec<&LateLink>> = HashMap::new();
    for link in late_links {
        late.entry(link.child).or_default().push(link);
    }
    let read_parents = |chunk: &Chunk, row: usize, out: &mut Vec<u32>| {
        out.clear();
        out.extend_from_slice(chunk.parents(row));
        for link in late.get(&chunk.ids[row]).into_iter().flatten() {
            out.insert(link.index, link.parent);
        }
    };

    let mut row_of = vec![0u32; count];
    let mut children = vec![0u32; count];
    let mut parents = Vec::new();
    for (index, chunk) in chunks.iter().enumerate() {
        for (row, id) in chunk.ids.iter().enumerate() {
            row_of[*id as usize] = (index * CHUNK_ROWS + row) as u32;
            read_parents(chunk, row, &mut parents);
            for parent in parents.iter().filter(|parent| **parent != MISSING_PARENT) {
                children[*parent as usize] += 1;
            }
        }
    }

    let locate = |id: u32| {
        let row = row_of[id as usize] as usize;
        (&*chunks[row / CHUNK_ROWS], row % CHUNK_ROWS)
    };
    let entry = |id: u32| {
        let (chunk, row) = locate(id);
        (chunk.times[row], Reverse(id))
    };
    let mut ready: BinaryHeap<_> = (0..count as u32).filter(|id| children[*id as usize] == 0).map(entry).collect();
    let mut builder = ChunkBuilder::default();
    let mut sorted = Vec::with_capacity(chunks.len());
    while let Some((time, Reverse(id))) = ready.pop() {
        let (chunk, row) = locate(id);
        read_parents(chunk, row, &mut parents);
        sorted.extend(builder.push(chunk.oids[row], time, id, &parents));
        for parent in parents.iter().filter(|parent| **parent != MISSING_PARENT) {
            children[*parent as usize] -= 1;
            if children[*parent as usize] == 0 {
                ready.push(entry(*parent));
            }
        }
    }
    sorted.extend(builder.finish());
    sorted
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect(run: impl FnOnce(Emit) -> Result<(), git2::Error>) -> (History, bool) {
        let mut history = History::default();
        let (mut replaced, mut finished) = (false, false);
        run(&mut |event| {
            match event {
                Event::Refs(refs) => history.refs = refs,
                Event::Append(chunks) => history.chunks.extend(chunks),
                Event::Replace(chunks) => {
                    history.chunks = chunks;
                    replaced = true;
                }
                Event::Finished => finished = true,
            }
            true
        })
        .unwrap();
        assert!(finished);
        (history, replaced)
    }

    fn oid(number: usize) -> Oid {
        Oid::from_str(&format!("{:040x}", (number + 1) as u128 * 0x9e37_79b9_7f4a_7c15_f39c_c060)).unwrap()
    }

    /// (日時, 親の番号) の並びから履歴を作る。先端は 0 番。
    fn walk_fake(commits: &[(i64, Vec<usize>)]) -> (History, bool) {
        let numbers: HashMap<Oid, usize> = (0..commits.len()).map(|n| (oid(n), n)).collect();
        collect(|emit| {
            walk(
                &[oid(0)],
                |oid| {
                    Ok(numbers.get(&oid).map(|n| Header {
                        time: commits[*n].0,
                        parents: commits[*n].1.iter().map(|parent| self::tests::oid(*parent)).collect(),
                    }))
                },
                emit,
            )
        })
    }

    fn numbers(history: &History, count: usize) -> Vec<usize> {
        let numbers: HashMap<Oid, usize> = (0..count).map(|n| (oid(n), n)).collect();
        (0..history.len()).map(|row| numbers[&history.oid(row)]).collect()
    }

    #[test]
    fn missing_parent_is_kept_as_an_open_line() {
        let (history, replaced) = walk_fake(&[(10, vec![1]), (9, vec![99])]);
        assert!(!replaced);
        assert_eq!(history.chunks[0].parents(1), [MISSING_PARENT]);
    }

    #[test]
    fn parent_shown_before_child_is_reordered() {
        // 0 が 1 と 2 をマージ。2 は時計が遅れていて、親の 3 より古い
        let commits = [(100, vec![1, 2]), (90, vec![3]), (10, vec![3]), (80, vec![])];
        let (history, replaced) = walk_fake(&commits);
        assert!(replaced);
        assert_eq!(numbers(&history, 4), [0, 1, 2, 3]);
        let parents: Vec<usize> = (0..4).map(|row| history.chunks[0].parents(row).len()).collect();
        assert_eq!(parents, [2, 1, 1, 0]);
    }

    /// 日時がでたらめな履歴でも、全件が 1 度ずつ、子が親より先に並ぶ。
    #[test]
    fn random_times_keep_children_first() {
        let count = 3000;
        let mut seed = 7u32;
        let mut next = |limit: usize| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as usize % limit
        };
        let commits: Vec<(i64, Vec<usize>)> = (0..count)
            .map(|n| {
                let left = count - n - 1;
                let time = (left * 10 + next(400)) as i64;
                // 必ず次のコミットを親に含め、全件に辿り着けるようにする
                let mut parents: Vec<usize> = (left > 0).then_some(n + 1).into_iter().collect();
                if left > 1 && next(3) == 0 {
                    parents.push(n + 2 + next((left - 1).min(30)));
                }
                (time, parents)
            })
            .collect();
        let (history, replaced) = walk_fake(&commits);
        assert!(replaced);
        let order = numbers(&history, count);
        let mut row_of = vec![usize::MAX; count];
        for (row, number) in order.iter().enumerate() {
            assert_eq!(row_of[*number], usize::MAX, "同じコミットが 2 度出た");
            row_of[*number] = row;
        }
        assert_eq!(order.len(), count);
        for (number, (_, parents)) in commits.iter().enumerate() {
            let row = row_of[number];
            let chunk = &history.chunks[row / CHUNK_ROWS];
            let shown: Vec<Oid> = chunk
                .parents(row % CHUNK_ROWS)
                .iter()
                .map(|id| {
                    let row = (0..count).find(|r| history.chunks[r / CHUNK_ROWS].ids[r % CHUNK_ROWS] == *id);
                    history.oid(row.unwrap())
                })
                .collect();
            assert_eq!(shown, parents.iter().map(|n| oid(*n)).collect::<Vec<_>>());
            for parent in parents {
                assert!(row < row_of[*parent]);
            }
        }
    }

    #[test]
    fn stops_when_receiver_is_gone() {
        let mut events = 0;
        walk(&[oid(0)], |_| Ok(Some(Header { time: 0, parents: vec![] })), &mut |_| {
            events += 1;
            false
        })
        .unwrap();
        assert_eq!(events, 1);
    }

    #[test]
    fn merges_remote_branches_only_with_their_local_branch() {
        use LabelKind::*;
        let mut labels: Vec<_> = [
            ("HEAD", Head),
            ("feature", Local),
            ("main", Local),
            ("fork/main", Remote),
            ("origin/HEAD", Remote),
            ("origin/main", Remote),
            ("origin/feature", Tag),
        ]
        .map(|(name, kind)| Label::new(name.into(), kind))
        .into();
        merge_remotes(&mut labels, |name| format!("origin/{name}"));
        let names: Vec<_> = labels.iter().map(|it| (&*it.name, it.remote.as_deref())).collect();
        assert_eq!(
            names,
            [
                ("HEAD", None),
                ("feature", None),
                ("main", Some("origin/main")),
                ("fork/main", None),
                ("origin/HEAD", None),
                ("origin/feature", None),
            ]
        );
        assert!(labels[2].is("main") && labels[2].is("origin/main") && !labels[2].is("fork/main"));
        // 同じ名前でも、タグとブランチは区別する
        let target = |tag| RefName { name: "origin/feature".into(), tag };
        assert!(labels[5].matches(&target(true)) && !labels[5].matches(&target(false)));
    }

    #[test]
    fn finds_the_remote_branch_of_a_local_branch() {
        let dir = std::env::temp_dir().join(format!("yalgi-upstream-{}", std::process::id()));
        let repo = Repository::init(&dir).unwrap();
        let mut config = repo.config().unwrap();
        config.set_str("remote.fork.url", "https://example.com/fork.git").unwrap();
        config.set_str("remote.fork.fetch", "+refs/heads/*:refs/remotes/fork/*").unwrap();
        for (branch, target) in [("same", "same"), ("other", "main")] {
            config.set_str(&format!("branch.{branch}.remote"), "fork").unwrap();
            config.set_str(&format!("branch.{branch}.merge"), &format!("refs/heads/{target}")).unwrap();
        }
        let names = ["same", "other", "untracked"].map(|branch| remote_name(&repo, branch));
        drop((config, repo));
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(names, ["fork/same", "origin/other", "origin/untracked"]);
    }

    #[test]
    fn parses_commit_header() {
        let header = parse_header(
            b"tree 4b825dc642cb6eb9a060e54bf8d69288fbee4904\n\
              parent 1111111111111111111111111111111111111111\n\
              author A B <a@example.com> 1 +0900\n\
              committer C D <c@example.com> 1700000000 -0130\n\nparent x\n",
        );
        assert_eq!((header.time, header.parents.len()), (1_700_000_000, 1));
    }

    #[test]
    fn loads_merge_and_empty_repository() {
        let dir = std::env::temp_dir().join(format!("yalgi-test-{}", std::process::id()));
        let repo = Repository::init(&dir).unwrap();
        assert_eq!(collect(|emit| load(&dir, emit)).0.len(), 0);

        let tree = repo.find_tree(repo.treebuilder(None).unwrap().write().unwrap()).unwrap();
        let commit = |time: i64, message: &str, parents: &[&git2::Commit]| {
            let who = git2::Signature::new("山田", "a@example.com", &git2::Time::new(time, 540)).unwrap();
            repo.find_commit(repo.commit(None, &who, &who, message, &tree, parents).unwrap()).unwrap()
        };
        let base = commit(0, "base", &[]);
        let left = commit(60, "left", &[&base]);
        let right = commit(120, "right", &[&base]);
        let merge = commit(180, "日本語の件名\n\n本文", &[&left, &right]);
        repo.reference("refs/heads/work", merge.id(), true, "").unwrap();

        let (history, _) = collect(|emit| load(&dir, emit));
        let order: Vec<Oid> = (0..history.len()).map(|row| history.oid(row)).collect();
        assert_eq!(order, [merge.id(), right.id(), left.id(), base.id()]);
        assert_eq!(history.time(1), 120);
        assert_eq!(history.refs.labels[&merge.id()], [Label::new("work".into(), LabelKind::Local)]);

        // 変更がなければ何も返さない
        assert!(check_update(&dir, &history.refs).unwrap().is_none());
        // ブランチが増えても、コミットが同じなら行は読み直さない
        repo.reference("refs/heads/another", merge.id(), true, "").unwrap();
        repo.set_head("refs/heads/another").unwrap();
        let update = check_update(&dir, &history.refs).unwrap().unwrap();
        assert!(update.chunks.is_none());
        let branches: Vec<_> = update.refs.branches.iter().map(|it| (&*it.name, it.current)).collect();
        assert_eq!(branches, [("another", true), ("work", false)]);
        let labels = |refs: &Refs| -> Vec<_> {
            refs.labels[&merge.id()].iter().map(|it| (it.name.clone(), it.current)).collect()
        };
        assert_eq!(labels(&update.refs), [("another".into(), true), ("work".into(), false)]);
        // 同じコミットにある別のブランチへ切り替えると、そちらが先頭に来る
        repo.set_head("refs/heads/work").unwrap();
        let switched = check_update(&dir, &update.refs).unwrap().unwrap();
        assert_eq!(labels(&switched.refs), [("work".into(), true), ("another".into(), false)]);
        // ブランチを介さないときだけ HEAD を出す
        repo.set_head_detached(merge.id()).unwrap();
        let detached = check_update(&dir, &update.refs).unwrap().unwrap();
        let expected = [("HEAD".into(), true), ("another".into(), false), ("work".into(), false)];
        assert_eq!(labels(&detached.refs), expected);
        repo.set_head("refs/heads/another").unwrap();
        // コミットが増えたら、全行を返す
        let newer = commit(240, "newer", &[&merge]);
        repo.reference("refs/heads/work", newer.id(), true, "").unwrap();
        let update = check_update(&dir, &update.refs).unwrap().unwrap();
        assert_eq!(update.refs.branches[0].oid, newer.id());
        assert_eq!(row_count(&update.chunks.unwrap()), 5);
        repo.reference("refs/heads/work", merge.id(), true, "").unwrap();
        let info = commit_info(&repo, merge.id()).unwrap();
        assert_eq!((&*info.summary, &*info.author), ("日本語の件名", "山田"));
        assert_eq!((&*info.email, &*info.committer), ("a@example.com", "山田"));
        assert_eq!(info.author_time, merge.author().when().seconds());

        // shallow の境界より先は、手元にあっても出さない
        std::fs::write(repo.path().join("shallow"), format!("{}\n{}\n", left.id(), right.id())).unwrap();
        assert_eq!(collect(|emit| load(&dir, emit)).0.len(), 3);

        std::fs::remove_dir_all(&dir).ok();
    }
}
