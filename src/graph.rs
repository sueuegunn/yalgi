//! コミットグラフの配置計算。
//!
//! 全行の線を保存すると大きな履歴でメモリを食うため、`CHECKPOINT_INTERVAL` 行ごとの
//! レーン状態だけを保存し、表示する行の線はそこから計算し直す。

use std::ops::Range;

const CHECKPOINT_INTERVAL: usize = 512;

/// 履歴に含まれない親 (shallow clone の境界など)。線は下端まで伸ばし続ける。
pub const MISSING_PARENT: u32 = u32::MAX;

/// 行番号で表した親子関係。親は必ず子より後ろの行にある。
#[derive(Default)]
pub struct Parents {
    offsets: Vec<u32>,
    rows: Vec<u32>,
}

impl Parents {
    pub fn push(&mut self, parents: impl IntoIterator<Item = u32>) {
        if self.offsets.is_empty() {
            self.offsets.push(0);
        }
        self.rows.extend(parents);
        self.offsets.push(self.rows.len() as u32);
    }

    pub fn len(&self) -> usize {
        self.offsets.len().saturating_sub(1)
    }

    fn of(&self, row: usize) -> &[u32] {
        &self.rows[self.offsets[row] as usize..self.offsets[row + 1] as usize]
    }

    pub fn shrink_to_fit(&mut self) {
        self.offsets.shrink_to_fit();
        self.rows.shrink_to_fit();
    }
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

/// 各レーンが次に到達する行。`None` は空き。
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

    fn advance(&mut self, row: u32, parents: &[u32], mut out: Option<&mut RowGraph>) {
        if let Some(out) = out.as_deref_mut() {
            for (lane, target) in self.0.iter().enumerate() {
                match target {
                    Some(target) if *target == row => out.incoming.push(lane as u16),
                    Some(_) => out.passing.push(lane as u16),
                    None => {}
                }
            }
        }

        let node = match self.0.iter().position(|target| *target == Some(row)) {
            Some(lane) => lane as u16,
            None => self.take_free(row),
        };
        for target in &mut self.0 {
            if *target == Some(row) {
                *target = None;
            }
        }

        if let Some(out) = out.as_deref_mut() {
            out.node = node;
        }
        for (index, &parent) in parents.iter().enumerate() {
            let existing = (parent != MISSING_PARENT)
                .then(|| self.0.iter().position(|target| *target == Some(parent)))
                .flatten();
            let lane = match existing {
                Some(lane) => lane as u16,
                None if index == 0 => {
                    self.0[node as usize] = Some(parent);
                    node
                }
                None => self.take_free(parent),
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

#[derive(Default)]
pub struct Graph {
    parents: Parents,
    checkpoints: Vec<Lanes>,
}

impl Graph {
    pub fn new(mut parents: Parents) -> Self {
        parents.shrink_to_fit();
        let mut lanes = Lanes::default();
        let mut checkpoints = Vec::with_capacity(parents.len() / CHECKPOINT_INTERVAL + 1);
        for row in 0..parents.len() {
            if row % CHECKPOINT_INTERVAL == 0 {
                let mut saved = lanes.clone();
                saved.0.shrink_to_fit();
                checkpoints.push(saved);
            }
            lanes.advance(row as u32, parents.of(row), None);
        }
        Self {
            parents,
            checkpoints,
        }
    }

    pub fn len(&self) -> usize {
        self.parents.len()
    }

    pub fn rows(&self, range: Range<usize>) -> Vec<RowGraph> {
        let end = range.end.min(self.len());
        if range.start >= end {
            return Vec::new();
        }
        let checkpoint = range.start / CHECKPOINT_INTERVAL;
        let mut lanes = self.checkpoints[checkpoint].clone();
        let mut rows = Vec::with_capacity(end - range.start);
        for row in checkpoint * CHECKPOINT_INTERVAL..end {
            let parents = self.parents.of(row);
            if row < range.start {
                lanes.advance(row as u32, parents, None);
            } else {
                let mut out = RowGraph::default();
                lanes.advance(row as u32, parents, Some(&mut out));
                rows.push(out);
            }
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(parents: &[&[u32]]) -> Graph {
        let mut list = Parents::default();
        for row in parents {
            list.push(row.iter().copied());
        }
        Graph::new(list)
    }

    fn row(node: u16, incoming: &[u16], outgoing: &[u16], passing: &[u16]) -> RowGraph {
        RowGraph {
            node,
            incoming: incoming.into(),
            outgoing: outgoing.into(),
            passing: passing.into(),
        }
    }

    #[test]
    fn empty_history() {
        assert!(Graph::default().rows(0..10).is_empty());
        assert!(graph(&[]).rows(0..10).is_empty());
    }

    #[test]
    fn linear_history_uses_one_lane() {
        assert_eq!(
            graph(&[&[1], &[2], &[]]).rows(0..3),
            [
                row(0, &[], &[0], &[]),
                row(0, &[0], &[0], &[]),
                row(0, &[0], &[], &[])
            ]
        );
    }

    #[test]
    fn merge_opens_and_closes_a_lane() {
        // 0 が 1 と 2 をマージし、どちらも 3 から分岐
        assert_eq!(
            graph(&[&[1, 2], &[3], &[3], &[]]).rows(0..4),
            [
                row(0, &[], &[0, 1], &[]),
                row(0, &[0], &[0], &[1]),
                row(1, &[1], &[0], &[0]),
                row(0, &[0], &[], &[]),
            ]
        );
    }

    #[test]
    fn missing_parents_keep_separate_lanes() {
        let rows = graph(&[&[MISSING_PARENT], &[MISSING_PARENT]]).rows(0..2);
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
        let mut parents = Parents::default();
        for r in 0..count {
            let left = count - r - 1;
            let n = if left == 0 { 0 } else { next(3).min(left) };
            parents.push(
                (0..n)
                    .map(|_| r + 1 + next(left.min(40)))
                    .collect::<Vec<_>>(),
            );
        }
        let graph = Graph::new(parents);
        let all = graph.rows(0..count as usize);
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
            assert_eq!(graph.rows(start..end), all[start..end]);
        }
    }
}
