//! スクロールの計算。スクロールバーの長さの単位は、使う側で揃っていれば何でもよい。

use gpui::{ScrollDelta, px};

/// つまみがこれより短くならないようにする
const MIN_THUMB: f32 = 24.;

/// ホイールの動きを、行の単位に直す。1 行に満たない端数は、次の動きに足す
#[derive(Default)]
pub struct Wheel {
    rest: f32,
}

impl Wheel {
    /// いま `line` 行目が上端にあるとき、`delta` だけ動かしたあとの行
    pub fn scroll(&mut self, line: usize, delta: ScrollDelta, row_height: f32) -> usize {
        let lines = match delta {
            ScrollDelta::Lines(delta) => delta.y,
            ScrollDelta::Pixels(delta) => delta.y / px(row_height),
        };
        // 向きを変えたら、前の向きの端数は捨てる
        if self.rest * lines < 0. {
            self.rest = 0.;
        }
        self.rest += lines;
        let whole = self.rest.trunc();
        self.rest -= whole;
        line.saturating_add_signed(-whole as isize)
    }
}

/// つまみの始まりと長さ。`shown` は見えている長さ、`total` は全体の長さ。全部が見えているなら `None`
pub fn thumb(track: f32, shown: f32, total: f32, position: f32) -> Option<(f32, f32)> {
    if total <= shown || track <= 0. {
        return None;
    }
    let length = (track * shown / total).max(MIN_THUMB).min(track);
    Some(((track - length) * (position / (total - shown)).clamp(0., 1.), length))
}

/// つまみの始まりを `start` に動かしたときの、スクロールの位置
pub fn position_at(track: f32, shown: f32, total: f32, start: f32) -> f32 {
    let Some((_, length)) = thumb(track, shown, total, 0.) else { return 0. };
    let room = track - length;
    if room <= 0. { 0. } else { (start / room).clamp(0., 1.) * (total - shown) }
}

#[cfg(test)]
mod tests {
    use gpui::point;

    use super::*;

    #[test]
    fn scrolls_by_whole_lines() {
        let mut wheel = Wheel::default();
        let mut scroll = |line, y| wheel.scroll(line, ScrollDelta::Pixels(point(px(0.), px(y))), 24.);
        assert_eq!([scroll(5, -18.), scroll(5, -18.), scroll(6, -18.)], [5, 6, 7]);
        // 戻るときは、前の端数を持ち越さない
        assert_eq!([scroll(7, -12.), scroll(7, 24.), scroll(0, 24.)], [7, 6, 0]);
    }

    #[test]
    fn hides_when_everything_is_visible() {
        assert_eq!(thumb(100., 50., 50., 0.), None);
        assert_eq!(thumb(100., 50., 0., 0.), None);
        assert_eq!(position_at(100., 50., 50., 10.), 0.);
    }

    #[test]
    fn dragging_reaches_both_ends_even_with_the_shortest_thumb() {
        for total in [60., 1000., 1_000_000.] {
            assert_eq!(thumb(500., 30., total, 0.).unwrap().0, 0.);
            let (start, length) = thumb(500., 30., total, total - 30.).unwrap();
            assert_eq!(start + length, 500.);
            assert_eq!(position_at(500., 30., total, start), total - 30.);
            assert_eq!(position_at(500., 30., total, -9.), 0.);
            assert_eq!(position_at(500., 30., total, 999.), total - 30.);
        }
    }
}
