//! スクロールバーのつまみの位置の計算。長さの単位は、使う側で揃っていれば何でもよい。

/// つまみがこれより短くならないようにする
const MIN_THUMB: f32 = 24.;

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
    use super::*;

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
