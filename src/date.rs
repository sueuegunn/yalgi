//! 日時の表示。この PC の時差で扱う。

use chrono::{Local, TimeZone};

pub fn format(seconds: i64) -> String {
    match Local.timestamp_opt(seconds, 0).earliest() {
        Some(time) => time.format("%Y-%m-%d %H:%M").to_string(),
        None => "(invalid date)".into(),
    }
}
