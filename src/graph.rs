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

/// 指定した行の線を計算する。
pub fn rows(chunks: &[Arc<Chunk>], range: Range<usize>) -> Vec<RowGraph> {
    let end = range.end.min(row_count(chunks));
    if range.start >= end {
        return Vec::new();
    }
    let first = range.start / CHUNK_ROWS;
    let mut lanes = chunks[first].lanes.clone();
    let mut rows = Vec::with_capacity(end - range.start);
    for row in first * CHUNK_ROWS..end {
        let (chunk, row_in_chunk) = (&chunks[row / CHUNK_ROWS], row % CHUNK_ROWS);
        let (id, parents) = (chunk.ids[row_in_chunk], chunk.parents(row_in_chunk));
        if row < range.start {
            lanes.advance(id, parents, None);
        } else {
            let mut out = RowGraph::default();
            lanes.advance(id, parents, Some(&mut out));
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
}

impl RowGraph {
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

    /// 行番号をそのまま id として使う履歴
    fn graph<P: AsRef<[u32]>>(parents: &[P]) -> Vec<Arc<Chunk>> {
        let mut builder = ChunkBuilder::default();
        let mut chunks = Vec::new();
        for (id, parents) in (0..).zip(parents) {
            chunks.extend(builder.push(Oid::ZERO_SHA1, 0, id, parents.as_ref()));
        }
        chunks.extend(builder.finish());
        chunks
    }

    fn row(node: u16, incoming: &[u16], outgoing: &[u16], passing: &[u16]) -> RowGraph {
        RowGraph { node, incoming: incoming.into(), outgoing: outgoing.into(), passing: passing.into() }
    }

    #[test]
    fn empty_history() {
        assert!(rows(&[], 0..10).is_empty());
    }

    #[test]
    fn linear_history_uses_one_lane() {
        assert_eq!(
            rows(&graph::<&[u32]>(&[&[1], &[2], &[]]), 0..3),
            [row(0, &[], &[0], &[]), row(0, &[0], &[0], &[]), row(0, &[0], &[], &[])]
        );
    }

    #[test]
    fn merge_opens_and_closes_a_lane() {
        // 0 が 1 と 2 をマージし、どちらも 3 から分岐
        assert_eq!(
            rows(&graph::<&[u32]>(&[&[1, 2], &[3], &[3], &[]]), 0..4),
            [row(0, &[], &[0, 1], &[]), row(0, &[0], &[0], &[1]), row(1, &[1], &[1], &[0]), row(0, &[0, 1], &[], &[]),]
        );
    }

    #[test]
    fn merged_root_does_not_look_like_the_continuation() {
        // 0 と 1 の最初の親は 3。1 は、親のない 2 もマージしている
        assert_eq!(
            rows(&graph::<&[u32]>(&[&[3], &[3, 2], &[], &[]]), 0..4),
            [row(0, &[], &[0], &[]), row(1, &[], &[1, 2], &[0]), row(2, &[2], &[], &[0, 1]), row(0, &[0, 1], &[], &[]),]
        );
    }

    #[test]
    fn missing_parents_keep_separate_lanes() {
        let rows = super::rows(&graph::<&[u32]>(&[&[MISSING_PARENT], &[MISSING_PARENT]]), 0..2);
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
        let all = rows(&graph, 0..count as usize);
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
            assert_eq!(rows(&graph, start..end), all[start..end]);
        }
    }
}
