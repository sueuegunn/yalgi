//! 履歴の概略。枝の先頭・分岐元・マージだけを残し、間の一本道を省く。

use std::collections::HashSet;

use git2::Oid;

use crate::{
    graph::{ChunkBuilder, MISSING_PARENT},
    history::History,
};

#[derive(Default)]
pub struct Overview {
    /// 残したコミットの行と、省いた一本道を 1 つにまとめた行。`refs` は空のまま使わない。
    /// まとめた行には、省いたうちでいちばん上のコミットを入れておく
    pub rows: History,
    /// まとめた行では省いたコミットの数、ほかの行では 0
    pub skipped: Vec<u32>,
    /// 残したコミットの数
    pub kept: usize,
}

#[derive(Clone, Copy, Default)]
struct Node {
    children: u32,
    /// マージで取り込まれた枝の先頭か
    merged: bool,
    present: bool,
    row: u32,
    /// 省いたぶんを飛ばした行き先と、飛ばした数
    target: u32,
    skipped: u32,
}

impl Overview {
    /// `history` は、子が必ず親より先に並んでいること。
    pub fn new(history: &History, tips: &HashSet<Oid>) -> Self {
        let commits = || {
            history.chunks.iter().flat_map(|chunk| (0..chunk.ids.len()).map(move |row| (&**chunk, row, chunk.ids[row])))
        };
        // 読み込みに失敗した履歴では、行のない親も指される
        let mut nodes: Vec<Node> = Vec::new();
        for (index, (chunk, row, id)) in commits().enumerate() {
            let parents = chunk.parents(row);
            let last = parents.iter().filter(|it| **it != MISSING_PARENT).fold(id, |last, it| last.max(*it)) as usize;
            if nodes.len() <= last {
                nodes.resize(last + 1, Node::default());
            }
            nodes[id as usize].present = true;
            nodes[id as usize].row = index as u32;
            for (index, &parent) in parents.iter().enumerate().filter(|(_, it)| **it != MISSING_PARENT) {
                nodes[parent as usize].children += 1;
                nodes[parent as usize].merged |= index > 0;
            }
        }

        // 親の行き先から先に決まるように、下から見る
        for chunk in history.chunks.iter().rev() {
            for row in (0..chunk.ids.len()).rev() {
                let id = chunk.ids[row];
                let node = nodes[id as usize];
                let next = match *chunk.parents(row) {
                    [parent] if parent != MISSING_PARENT => Some(nodes[parent as usize]).filter(|it| it.present),
                    _ => None,
                };
                let (target, skipped) = match next {
                    Some(next) if node.children == 1 && !node.merged && !tips.contains(&chunk.oids[row]) => {
                        (next.target, next.skipped + 1)
                    }
                    _ => (id, 0),
                };
                nodes[id as usize] = Node { target, skipped, ..node };
            }
        }

        let mut builder = ChunkBuilder::default();
        let mut this = Self::default();
        let mut parents = Vec::new();
        for (chunk, row, id) in commits().filter(|(_, _, id)| nodes[*id as usize].target == *id) {
            let node = |parent: u32| nodes.get(parent as usize).filter(|it| it.present);
            parents.clear();
            parents.extend(chunk.parents(row).iter().map(|it| node(*it).map_or(MISSING_PARENT, |node| node.target)));
            // 2 番目以降の親は必ず残るので、省かれるのは最初の親の側だけ
            let gap =
                chunk.parents(row).first().and_then(|it| Some((*it, node(*it)?))).filter(|(_, it)| it.skipped > 0);
            if let Some((first, _)) = gap {
                parents[0] = first;
            }
            this.kept += 1;
            this.skipped.push(0);
            this.rows.chunks.extend(builder.push(chunk.oids[row], chunk.times[row], id, &parents));
            // 省いたコミットの子は 1 つだけなので、その子のすぐ下に置いても順序は崩れない
            if let Some((first, node)) = gap {
                let row = node.row as usize;
                this.skipped.push(node.skipped);
                this.rows.chunks.extend(builder.push(history.oid(row), history.time(row), first, &[node.target]));
            }
        }
        this.rows.chunks.extend(builder.finish());
        this
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph;

    fn oid(id: u32) -> Oid {
        Oid::from_str(&format!("{:040x}", id + 1)).unwrap()
    }

    fn overview(parents: &[&[u32]], tips: &[u32]) -> (Vec<u32>, Overview) {
        let mut builder = ChunkBuilder::default();
        let mut history = History::default();
        for (id, parents) in (0..).zip(parents) {
            history.chunks.extend(builder.push(oid(id), 0, id, parents));
        }
        history.chunks.extend(builder.finish());
        let overview = Overview::new(&history, &tips.iter().map(|id| oid(*id)).collect());
        let ids = overview.rows.chunks.iter().flat_map(|chunk| chunk.ids.clone()).collect();
        (ids, overview)
    }

    #[test]
    fn keeps_tips_merges_and_forks() {
        // 3 が 5 をマージし、どちらの枝も 7 から分かれている
        let (ids, overview) = overview(&[&[1], &[2], &[3], &[4, 5], &[6], &[7], &[7], &[8], &[]], &[0]);
        assert_eq!(ids, [0, 1, 3, 4, 5, 7, 8]);
        assert_eq!(overview.skipped, [0, 2, 0, 2, 0, 0, 0]);
        assert_eq!(overview.kept, 5);
        let rows = graph::rows(&overview.rows.chunks, 0..7, None);
        assert_eq!((rows[2].node, &rows[2].outgoing[..]), (0, &[0, 1][..]));
        // まとめた行は、自分の列をまっすぐ通る
        assert_eq!((rows[3].node, &rows[3].incoming[..], &rows[3].outgoing[..]), (0, &[0][..], &[0][..]));
        assert_eq!((rows[4].node, &rows[4].passing[..]), (1, &[0][..]));
        assert_eq!((rows[5].node, &rows[5].incoming[..]), (0, &[0, 1][..]));
    }

    #[test]
    fn keeps_a_branch_in_the_middle_and_the_shallow_end() {
        let (ids, overview) = overview(&[&[1], &[2], &[3], &[4], &[5], &[MISSING_PARENT]], &[0, 2]);
        assert_eq!(ids, [0, 1, 2, 3, 5]);
        assert_eq!(overview.skipped, [0, 1, 0, 2, 0]);
    }

    #[test]
    fn survives_an_unfinished_history() {
        let (ids, _) = overview(&[&[1], &[2], &[9]], &[0]);
        assert_eq!(ids, [0, 1, 2]);
        assert!(overview(&[], &[]).0.is_empty());
    }
}
