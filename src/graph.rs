//! コミットグラフの配置計算。
//!
//! 全行の線を保存すると大きな履歴でメモリを食うため、`CHUNK_ROWS` 行ごとの
//! レーン状態だけを保存し、表示する行の線はそこから計算し直す。
//!
//! コミットは行番号ではなく、見つけた順の番号 (`id`) で指す。親の行がまだ
//! 決まっていなくても線を引けるので、履歴を先頭から少しずつ追加できる。

use std::{ops::Range, sync::Arc};

use git2::Oid;

pub const CHUNK_ROWS: usize = 512;

/// 手元にない親 (shallow clone の境界など)。線は下端まで伸ばし続ける。
pub const MISSING_PARENT: u32 = u32::MAX;

/// 連続する `CHUNK_ROWS` 行。最後のものだけ短いことがある。
#[derive(Default)]
pub struct Chunk {
    /// 先頭行の直前のレーン状態
    lanes: Lanes,
    pub oids: Vec<Oid>,
    /// コミット日時 (UNIX 秒)
    pub times: Vec<i64>,
    pub ids: Vec<u32>,
    /// 各行の親が `parents` のどこで終わるか
    parent_ends: Vec<u32>,
    parents: Vec<u32>,
}

impl Chunk {
    fn starting_at(lanes: &Lanes) -> Self {
        let mut lanes = lanes.clone();
        lanes.0.shrink_to_fit();
        Self {
            lanes,
            oids: Vec::with_capacity(CHUNK_ROWS),
            times: Vec::with_capacity(CHUNK_ROWS),
            ids: Vec::with_capacity(CHUNK_ROWS),
            parent_ends: Vec::with_capacity(CHUNK_ROWS),
            parents: Vec::new(),
        }
    }

    pub fn parents(&self, row: usize) -> &[u32] {
        let start = if row == 0 { 0 } else { self.parent_ends[row - 1] };
        &self.parents[start as usize..self.parent_ends[row] as usize]
    }
}

/// 行を上から順に受け取り、`Chunk` に区切る。
#[derive(Default)]
pub struct ChunkBuilder {
    lanes: Lanes,
    chunk: Option<Chunk>,
}

impl ChunkBuilder {
    /// 1 行追加する。区切りに達したら、できあがった `Chunk` を返す。
    pub fn push(&mut self, oid: Oid, time: i64, id: u32, parents: &[u32]) -> Option<Arc<Chunk>> {
        let chunk = self.chunk.get_or_insert_with(|| Chunk::starting_at(&self.lanes));
        chunk.oids.push(oid);
        chunk.times.push(time);
        chunk.ids.push(id);
        chunk.parents.extend_from_slice(parents);
        chunk.parent_ends.push(chunk.parents.len() as u32);
        self.lanes.advance(id, parents, None);
        if chunk.oids.len() == CHUNK_ROWS { self.finish() } else { None }
    }

    /// 途中までの行を取り出す。これ以降は `push` しないこと。
    pub fn finish(&mut self) -> Option<Arc<Chunk>> {
        let mut chunk = self.chunk.take()?;
        chunk.parents.shrink_to_fit();
        Some(Arc::new(chunk))
    }
}

pub fn row_count(chunks: &[Arc<Chunk>]) -> usize {
    chunks.last().map_or(0, |last| (chunks.len() - 1) * CHUNK_ROWS + last.oids.len())
}

/// 選んだブランチに関連するコミットだけを目立たせるための印。
///
/// 最初の親をたどって続く一本道を「線」と呼ぶ。関連するのは次のもの。
/// - 分岐元の線、マージで取り込んだ線、マージで取り込まれた先の線。分岐やマージより後も含む
/// - 先頭から、分岐元の線に入らずに親をたどって着けるコミット。分岐元にマージされただけの枝は含まない
pub struct Highlight {
    /// id ごとに、関連するか
    related: Vec<bool>,
    /// `chunks` の各先頭で、どのレーンが目立たせる線か
    starts: Vec<Vec<bool>>,
}

/// 履歴を線に分けたもの。どれも id で引く。
struct Threads {
    first_parents: Vec<u32>,
    /// 属する線。線は、いちばん上のコミットの id で表す
    thread: Vec<u32>,
    /// 線が下で突き当たる、ほかの線のコミット
    fork: Vec<u32>,
}

impl Threads {
    /// `start` から、ほかの線に突き当たるまでを 1 本の線にする。
    fn claim(&mut self, start: u32) {
        let mut id = start;
        while id != MISSING_PARENT && self.thread[id as usize] == MISSING_PARENT {
            self.thread[id as usize] = start;
            id = self.first_parents[id as usize];
        }
        // すでに線に入っているコミットから始めたときは、何も変えない
        if id != start {
            self.fork[start as usize] = id;
        }
    }
}

impl Highlight {
    /// `trunks` は、幹として扱うブランチの先頭。枝分かれしたところでは、幹のほうを分岐元とみなす。
    pub fn new(chunks: &[Arc<Chunk>], tip: Oid, trunks: &[Oid]) -> Self {
        let related = Self::find_related(chunks, tip, trunks);
        let is_related = |id: u32| related.get(id as usize).copied().unwrap_or(false);
        let mut lanes = Lanes::default();
        let mut lit = Vec::new();
        let mut starts = Vec::with_capacity(chunks.len());
        for chunk in chunks {
            starts.push(lit.clone());
            for (row, &id) in chunk.ids.iter().enumerate() {
                let mut graph = RowGraph::default();
                lanes.advance(id, chunk.parents(row), Some(&mut graph));
                follow(&mut lit, &lanes, &graph, is_related(id), &is_related);
            }
        }
        Self { related, starts }
    }

    fn find_related(chunks: &[Arc<Chunk>], tip: Oid, trunks: &[Oid]) -> Vec<bool> {
        let commits = || chunks.iter().flat_map(|chunk| (0..chunk.ids.len()).map(move |row| (&**chunk, row)));
        let Some(tip) = commits().find(|(chunk, row)| chunk.oids[*row] == tip).map(|(chunk, row)| chunk.ids[row])
        else {
            return Vec::new();
        };

        let known = |id: &u32| *id != MISSING_PARENT;
        let count = commits()
            .flat_map(|(chunk, row)| chunk.parents(row).iter().copied().chain([chunk.ids[row]]))
            .filter(known)
            .max()
            .map_or(0, |id| id as usize + 1);
        let mut threads = Threads {
            first_parents: vec![MISSING_PARENT; count],
            thread: vec![MISSING_PARENT; count],
            fork: vec![MISSING_PARENT; count],
        };
        for (chunk, row) in commits() {
            let id = chunk.ids[row];
            threads.first_parents[id as usize] = chunk.parents(row).first().copied().unwrap_or(MISSING_PARENT);
        }
        commits()
            .filter(|(chunk, row)| trunks.contains(&chunk.oids[*row]))
            .for_each(|(chunk, row)| threads.claim(chunk.ids[row]));
        commits().for_each(|(chunk, row)| threads.claim(chunk.ids[row]));

        let thread = |id: u32| threads.thread[id as usize];
        let mut related = vec![false; count];
        let mut own = vec![false; count];
        let mut id = tip;
        while id != MISSING_PARENT {
            related[thread(id) as usize] = true;
            own[id as usize] = thread(id) == thread(tip);
            id = threads.first_parents[id as usize];
        }
        // ここまでで印の付いた線は、選んだ枝と、その分岐元だけ
        let origin = |id: u32| known(&thread(id)) && thread(id) != thread(tip) && related[thread(id) as usize];
        let mut ancestor = vec![false; count];
        ancestor[tip as usize] = true;
        for (chunk, row) in commits() {
            if ancestor[chunk.ids[row] as usize] {
                let parents = chunk.parents(row).iter().filter(|it| known(it) && !origin(**it));
                parents.for_each(|it| ancestor[*it as usize] = true);
            }
        }
        for (chunk, row) in commits() {
            let id = chunk.ids[row];
            // 読み込みの途中では、行のない親はどの線にも属していない
            for &parent in chunk.parents(row).iter().skip(1).filter(|it| known(it) && known(&thread(**it))) {
                if own[id as usize] {
                    related[thread(parent) as usize] = true;
                } else if own[parent as usize] {
                    // 選んだ枝から分かれた枝 (その先でさらに分かれたものも含む) が、選んだ枝を取り込み直しただけなら含めない
                    let mut fork = threads.fork[thread(id) as usize];
                    while fork != MISSING_PARENT && !own[fork as usize] {
                        fork = threads.fork[thread(fork) as usize];
                    }
                    if fork == MISSING_PARENT {
                        related[thread(id) as usize] = true;
                    }
                }
            }
        }
        let is_related =
            |id: usize| ancestor[id] || (known(&threads.thread[id]) && related[threads.thread[id] as usize]);
        (0..count).map(is_related).collect()
    }

    fn is_related(&self, id: u32) -> bool {
        self.related.get(id as usize).copied().unwrap_or(false)
    }
}

/// 目立たせる線の印を、1 行下へ進める。`lanes` は進めたあとの状態。
/// この行から出る線のうち、目立たせないものを返す。
fn follow(
    lit: &mut Vec<bool>,
    lanes: &Lanes,
    graph: &RowGraph,
    related: bool,
    is_related: &impl Fn(u32) -> bool,
) -> Vec<u16> {
    let needed = graph.incoming.iter().chain(&graph.outgoing).max().map_or(0, |lane| usize::from(*lane) + 1);
    if lit.len() < needed {
        lit.resize(needed, false);
    }
    for lane in &graph.incoming {
        lit[usize::from(*lane)] = false;
    }
    let mut dim = Vec::new();
    for lane in &graph.outgoing {
        let to_related = |target: u32| target == MISSING_PARENT || is_related(target);
        if related && lanes.0[usize::from(*lane)].is_some_and(to_related) {
            // ほかの線に合流したときは、どちらかが目立たせる線なら目立たせる
            lit[usize::from(*lane)] = true;
        } else {
            dim.push(*lane);
        }
    }
    dim
}

/// 指定した行の線を計算する。`highlight` を作ったあとに増えた行には、印を付けない。
pub fn rows(chunks: &[Arc<Chunk>], range: Range<usize>, highlight: Option<&Highlight>) -> Vec<RowGraph> {
    let end = range.end.min(row_count(chunks));
    if range.start >= end {
        return Vec::new();
    }
    let first = range.start / CHUNK_ROWS;
    let highlight = highlight.filter(|it| first < it.starts.len());
    let mut lanes = chunks[first].lanes.clone();
    let mut lit = highlight.map(|it| it.starts[first].clone()).unwrap_or_default();
    let mut rows = Vec::with_capacity(end - range.start);
    for row in first * CHUNK_ROWS..end {
        let (chunk, row_in_chunk) = (&chunks[row / CHUNK_ROWS], row % CHUNK_ROWS);
        let (id, parents) = (chunk.ids[row_in_chunk], chunk.parents(row_in_chunk));
        if row < range.start && highlight.is_none() {
            lanes.advance(id, parents, None);
            continue;
        }
        let mut out = RowGraph::default();
        lanes.advance(id, parents, Some(&mut out));
        if let Some(highlight) = highlight {
            let related = highlight.is_related(id);
            let is_dim = |lane: &u16, lit: &[bool]| !lit.get(usize::from(*lane)).copied().unwrap_or(false);
            out.dim_node = !related;
            out.dim_above =
                out.incoming.iter().chain(&out.passing).copied().filter(|lane| is_dim(lane, &lit)).collect();
            out.dim_outgoing = follow(&mut lit, &lanes, &out, related, &|id| highlight.is_related(id));
            out.dim_below = out.below().into_iter().filter(|lane| is_dim(lane, &lit)).collect();
        }
        if row >= range.start {
            rows.push(out);
        }
    }
    rows
}

/// 1 行分の線。値はすべてレーン番号。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RowGraph {
    pub node: u16,
    /// 上端からこの行のコミットへ入る線
    pub incoming: Vec<u16>,
    /// この行のコミットから下端へ出る線
    pub outgoing: Vec<u16>,
    /// コミットに触れず素通りする線
    pub passing: Vec<u16>,
    /// 目立たせないコミットか
    pub dim_node: bool,
    /// 上端と下端で、目立たせない線
    pub dim_above: Vec<u16>,
    pub dim_below: Vec<u16>,
    /// このコミットから出る線のうち、目立たせないもの
    pub dim_outgoing: Vec<u16>,
}

impl RowGraph {
    /// この行に出ているいちばん右の列
    pub fn last_lane(&self) -> u16 {
        self.incoming.iter().chain(&self.outgoing).chain(&self.passing).copied().fold(self.node, u16::max)
    }

    /// この行の下端に出ている線
    pub fn below(&self) -> Vec<u16> {
        let own = self.outgoing.iter().filter(|lane| !self.passing.contains(lane));
        self.passing.iter().chain(own).copied().collect()
    }
}

/// 各レーンが次に到達するコミットの id。`None` は空き。
#[derive(Clone, Default)]
struct Lanes(Vec<Option<u32>>);

impl Lanes {
    fn take_free(&mut self, target: u32) -> u16 {
        let lane = match self.0.iter().position(Option::is_none) {
            Some(lane) => lane,
            None => {
                self.0.push(None);
                self.0.len() - 1
            }
        };
        self.0[lane] = Some(target);
        lane as u16
    }

    fn advance(&mut self, id: u32, parents: &[u32], mut out: Option<&mut RowGraph>) {
        if let Some(out) = out.as_deref_mut() {
            for (lane, target) in self.0.iter().enumerate() {
                match target {
                    Some(target) if *target == id => out.incoming.push(lane as u16),
                    Some(_) => out.passing.push(lane as u16),
                    None => {}
                }
            }
        }

        let node = match self.0.iter().position(|target| *target == Some(id)) {
            Some(lane) => lane as u16,
            None => self.take_free(id),
        };
        for target in &mut self.0 {
            if *target == Some(id) {
                *target = None;
            }
        }

        if let Some(out) = out.as_deref_mut() {
            out.node = node;
        }
        for (index, &parent) in parents.iter().enumerate() {
            let lane = if index == 0 {
                // 同じ親へ向かう線がほかにあっても、枝分かれした行が分かるように、親の行まで合流させない
                self.0[node as usize] = Some(parent);
                node
            } else {
                match self.0.iter().position(|target| parent != MISSING_PARENT && *target == Some(parent)) {
                    Some(lane) => lane as u16,
                    None => self.take_free(parent),
                }
            };
            if let Some(out) = out.as_deref_mut()
                && !out.outgoing.contains(&lane)
            {
                out.outgoing.push(lane);
            }
        }
        while self.0.last() == Some(&None) {
            self.0.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn oid(id: u32) -> Oid {
        Oid::from_str(&format!("{:040x}", id + 1)).unwrap()
    }

    /// 行番号をそのまま id として使う履歴
    fn graph<P: AsRef<[u32]>>(parents: &[P]) -> Vec<Arc<Chunk>> {
        let mut builder = ChunkBuilder::default();
        let mut chunks = Vec::new();
        for (id, parents) in (0..).zip(parents) {
            chunks.extend(builder.push(oid(id), 0, id, parents.as_ref()));
        }
        chunks.extend(builder.finish());
        chunks
    }

    fn row(node: u16, incoming: &[u16], outgoing: &[u16], passing: &[u16]) -> RowGraph {
        RowGraph {
            node,
            incoming: incoming.into(),
            outgoing: outgoing.into(),
            passing: passing.into(),
            ..Default::default()
        }
    }

    #[test]
    fn empty_history() {
        assert!(rows(&[], 0..10, None).is_empty());
    }

    #[test]
    fn linear_history_uses_one_lane() {
        assert_eq!(
            rows(&graph::<&[u32]>(&[&[1], &[2], &[]]), 0..3, None),
            [row(0, &[], &[0], &[]), row(0, &[0], &[0], &[]), row(0, &[0], &[], &[])]
        );
    }

    #[test]
    fn merge_opens_and_closes_a_lane() {
        // 0 が 1 と 2 をマージし、どちらも 3 から分岐
        assert_eq!(
            rows(&graph::<&[u32]>(&[&[1, 2], &[3], &[3], &[]]), 0..4, None),
            [row(0, &[], &[0, 1], &[]), row(0, &[0], &[0], &[1]), row(1, &[1], &[1], &[0]), row(0, &[0, 1], &[], &[]),]
        );
    }

    #[test]
    fn merged_root_does_not_look_like_the_continuation() {
        // 0 と 1 の最初の親は 3。1 は、親のない 2 もマージしている
        assert_eq!(
            rows(&graph::<&[u32]>(&[&[3], &[3, 2], &[], &[]]), 0..4, None),
            [row(0, &[], &[0], &[]), row(1, &[], &[1, 2], &[0]), row(2, &[2], &[], &[0, 1]), row(0, &[0, 1], &[], &[]),]
        );
    }

    #[test]
    fn missing_parents_keep_separate_lanes() {
        let rows = super::rows(&graph::<&[u32]>(&[&[MISSING_PARENT], &[MISSING_PARENT]]), 0..2, None);
        assert_eq!(rows[1], row(1, &[], &[1], &[0]));
    }

    /// 擬似乱数の履歴で、隣り合う行の線がつながることと、途中から計算しても同じ結果になることを確かめる。
    #[test]
    fn random_history_is_continuous_and_seekable() {
        let count = 3000u32;
        let mut seed = 12345u32;
        let mut next = |limit: u32| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) % limit
        };
        let mut parents = Vec::new();
        for r in 0..count {
            let left = count - r - 1;
            let n = if left == 0 { 0 } else { next(3).min(left) };
            parents.push((0..n).map(|_| r + 1 + next(left.min(40))).collect::<Vec<_>>());
        }
        let graph = graph(&parents);
        assert_eq!(row_count(&graph), count as usize);
        let all = rows(&graph, 0..count as usize, None);
        assert_eq!(all.len(), count as usize);

        for (r, pair) in all.windows(2).enumerate() {
            let mut bottom = [&pair[0].outgoing[..], &pair[0].passing[..]].concat();
            let mut top = [&pair[1].incoming[..], &pair[1].passing[..]].concat();
            bottom.sort();
            bottom.dedup();
            top.sort();
            assert_eq!(bottom, top, "{r} 行目と次の行で線がつながっていない");
        }
        for start in [0, 1, 511, 512, 513, 1500, 2990] {
            let end = (start + 60).min(count as usize);
            assert_eq!(rows(&graph, start..end, None), all[start..end]);
        }
    }

    #[test]
    fn highlights_the_branch_and_the_lines_it_touches() {
        // 0-1-5 が幹。1 は 4 をマージし、2 と 3 は 5 から分かれたまま
        let graph = graph::<&[u32]>(&[&[1], &[5, 4], &[5], &[5], &[5], &[]]);
        let dim = |tip| {
            let rows = rows(&graph, 0..6, Some(&Highlight::new(&graph, oid(tip), &[oid(0)])));
            (0..6).filter(|row| rows[*row].dim_node).collect::<Vec<_>>()
        };
        assert_eq!(dim(0), [2, 3]);
        assert_eq!(dim(2), [3, 4]);
        assert_eq!(dim(4), [2, 3]);

        let rows = rows(&graph, 0..6, Some(&Highlight::new(&graph, oid(2), &[oid(0)])));
        // 幹は目立たせるが、そこへマージされた関係のない枝への線は目立たせない
        assert_eq!((&rows[1].dim_outgoing[..], &rows[1].dim_below[..]), (&[1][..], &[1][..]));
        assert_eq!((&rows[2].dim_above[..], &rows[2].dim_outgoing[..]), (&[1][..], &[][..]));
    }

    #[test]
    fn branches_merged_into_the_origin_are_not_related() {
        // 1-3-5-7 が幹。0 は 3 から分かれ、2 を取り込んだ。2 は 4 を取り込んでいる。
        // 幹は、0 が分かれる前に 6 をマージした
        let graph = graph::<&[u32]>(&[&[3, 2], &[3], &[5, 4], &[5, 6], &[5], &[7], &[7], &[]]);
        let related = |tip| Highlight::new(&graph, oid(tip), &[oid(1)]).related;
        assert_eq!(related(0), [true, true, true, true, true, true, false, true]);
        // 幹を選んだときは、幹にマージされた枝も目立たせる
        assert_eq!(related(1), [false, true, false, true, false, true, true, true]);
    }

    #[test]
    fn branches_that_only_catch_up_with_the_trunk_are_not_related() {
        // 0-3-4 が幹。2 は幹から分かれ、1 はその 2 から分かれて、幹の 3 を取り込み直した
        let graph = graph::<&[u32]>(&[&[3], &[2, 3], &[4], &[4], &[]]);
        assert_eq!(Highlight::new(&graph, oid(0), &[oid(0)]).related, [true, false, false, true, true]);
    }

    #[test]
    fn the_trunk_is_the_origin_even_if_the_branch_is_newer() {
        // 0 が枝、1-2 が幹で、どちらも 3 から分かれている
        let graph = graph::<&[u32]>(&[&[3], &[2], &[3], &[4], &[]]);
        let related = |trunks: &[Oid]| Highlight::new(&graph, oid(0), trunks).related;
        assert_eq!(related(&[oid(1)]), [true; 5]);
        assert_eq!(related(&[]), [true, false, false, true, true]);
    }

    #[test]
    fn highlight_continues_over_chunks() {
        // 偶数と奇数の 2 本の枝が並んで続く
        let count = CHUNK_ROWS as u32 * 3;
        let parents: Vec<_> = (0..count).map(|id| if id + 2 < count { vec![id + 2] } else { vec![] }).collect();
        let graph = graph(&parents);
        let highlight = Highlight::new(&graph, oid(CHUNK_ROWS as u32 + 1), &[]);
        let all = rows(&graph, 0..count as usize, Some(&highlight));
        for (id, row) in all.iter().enumerate() {
            assert_eq!(row.dim_node, id % 2 == 0, "{id}");
        }
        for start in [0, 511, 512, 513, 1024, 1100] {
            assert_eq!(rows(&graph, start..start + 60, Some(&highlight)), all[start..start + 60]);
        }
    }
}
