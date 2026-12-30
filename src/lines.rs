//! 画面の行と、コミットの行の対応。ブランチ名などが付いたコミットは、名前を並べる行のぶんだけ多く使う。

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Commit(usize),
    /// `row` のコミットに付いた名前を並べる、`index` 番目の行
    Names {
        row: usize,
        index: usize,
    },
}

impl Line {
    pub fn row(self) -> usize {
        match self {
            Self::Commit(row) | Self::Names { row, .. } => row,
        }
    }
}

struct Named {
    row: usize,
    /// このコミットまでに、名前のために使った行の合計
    total: usize,
}

#[derive(Default)]
pub struct Lines {
    rows: usize,
    /// 名前の付いたコミット。上から順
    named: Vec<Named>,
}

impl Lines {
    pub fn len(&self) -> usize {
        self.rows + self.named.last().map_or(0, |it| it.total)
    }

    /// コミットの行を `rows` 行まで増やす。`name_lines` は、名前を並べるのに使う行の数を返す。
    pub fn extend(&mut self, rows: usize, name_lines: impl Fn(usize) -> usize) {
        let mut total = self.named.last().map_or(0, |it| it.total);
        for row in self.rows..rows {
            let count = name_lines(row);
            if count > 0 {
                total += count;
                self.named.push(Named { row, total });
            }
        }
        self.rows = rows;
    }

    fn total_before(&self, index: usize) -> usize {
        index.checked_sub(1).map_or(0, |index| self.named[index].total)
    }

    pub fn line_of(&self, row: usize) -> usize {
        row + self.total_before(self.named.partition_point(|it| it.row < row))
    }

    pub fn at(&self, line: usize) -> Line {
        let index = self.named.partition_point(|it| it.row + it.total < line);
        let before = self.total_before(index);
        match self.named.get(index) {
            Some(it) if line > it.row + before => Line::Names { row: it.row, index: line - it.row - before - 1 },
            _ => Line::Commit(line - before),
        }
    }
}

/// 幅に収まるように、並べるものを行に分ける。各行がどこで終わるかを返す。
/// 1 つで幅を超えるものは、それだけで 1 行にする。
pub fn wrap(widths: impl IntoIterator<Item = f32>, gap: f32, max: f32) -> Vec<usize> {
    let mut ends = Vec::new();
    let (mut used, mut count) = (0., 0);
    for width in widths {
        if used > 0. && used + gap + width > max {
            ends.push(count);
            used = 0.;
        }
        used += if used > 0. { gap + width } else { width };
        count += 1;
    }
    if count > 0 {
        ends.push(count);
    }
    ends
}

#[cfg(test)]
mod tests {
    use super::{Line::*, *};

    #[test]
    fn names_take_the_following_lines() {
        let name_lines = |row| [1, 3, 0, 0, 2, 0][row];
        let mut lines = Lines::default();
        // 少しずつ増やしても、まとめて増やしたのと同じになる
        lines.extend(2, name_lines);
        lines.extend(6, name_lines);
        let mut expected = Vec::new();
        for row in 0..6 {
            expected.push(Commit(row));
            expected.extend((0..name_lines(row)).map(|index| Names { row, index }));
        }
        assert_eq!(lines.len(), expected.len());
        for (line, it) in expected.into_iter().enumerate() {
            assert_eq!(lines.at(line), it);
            if let Commit(row) = it {
                assert_eq!(lines.line_of(row), line);
            }
        }
    }

    #[test]
    fn wraps_without_splitting() {
        assert_eq!(wrap([40., 40., 40.], 10., 90.), [2, 3]);
        assert_eq!(wrap([40., 200., 40.], 10., 90.), [1, 2, 3]);
        assert_eq!(wrap([200.], 10., 90.), [1]);
        assert!(wrap([], 10., 90.).is_empty());
    }
}
