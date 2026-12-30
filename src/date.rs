//! 日時の表示。この PC の時差で扱う。

use chrono::{Local, TimeZone};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Date {
    /// 年・月・日。区切りの `-` も含む
    pub day_parts: [String; 3],
    pub time: String,
}

impl Date {
    pub fn new(seconds: i64) -> Self {
        match Local.timestamp_opt(seconds, 0).earliest() {
            Some(time) => Self {
                day_parts: ["%Y-", "%m-", "%d"].map(|format| time.format(format).to_string()),
                time: time.format("%H:%M").to_string(),
            },
            None => Self { day_parts: Default::default(), time: "(invalid date)".into() },
        }
    }

    /// 年・月・日のそれぞれを表示するか。上の行と同じあいだは省き、変わったところから下の位は必ず出す。
    pub fn shown_parts(&self, above: Option<&Self>) -> [bool; 3] {
        let mut changed = above.is_none();
        std::array::from_fn(|index| {
            changed |= above.is_some_and(|above| above.day_parts[index] != self.day_parts[index]);
            changed
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omits_only_what_is_the_same_as_above() {
        let date = |year: &str, month: &str, day: &str| Date {
            day_parts: [year, month, day].map(str::to_owned),
            time: "00:00".into(),
        };
        let above = date("2026-", "01-", "05");
        for (it, expected) in [
            (date("2026-", "01-", "05"), [false, false, false]),
            (date("2026-", "01-", "04"), [false, false, true]),
            // 日が同じでも、月や年が変わったら出す
            (date("2026-", "02-", "05"), [false, true, true]),
            (date("2025-", "01-", "05"), [true, true, true]),
        ] {
            assert_eq!(it.shown_parts(Some(&above)), expected);
        }
        assert_eq!(above.shown_parts(None), [true, true, true]);
    }
}
