//! 日時の表示と入力の解釈。どちらもこの PC の時差で扱う。

use chrono::{Days, Local, Months, NaiveDate, NaiveDateTime, TimeDelta, TimeZone};

pub fn format(seconds: i64) -> String {
    match Local.timestamp_opt(seconds, 0).earliest() {
        Some(time) => time.format("%Y-%m-%d %H:%M").to_string(),
        None => "(不正な日時)".into(),
    }
}

/// `2024` `2024-05` `2024-05-10` `2024-05-10 13:45` と、区切りなしの `20240510` などを受け付け、
/// その年・月・日・分の最後の瞬間を UNIX 秒で返す。
pub fn parse_end(text: &str) -> Option<i64> {
    let mut parts: Vec<&str> = text.split(|c: char| !c.is_ascii_digit()).filter(|part| !part.is_empty()).collect();
    if let [digits] = parts[..]
        && digits.len() > 4
    {
        if !matches!(digits.len(), 6 | 8 | 12) {
            return None;
        }
        parts = vec![&digits[..4]];
        parts.extend((4..digits.len()).step_by(2).map(|at| &digits[at..at + 2]));
    }
    if parts.first()?.len() != 4 {
        return None;
    }
    let numbers = parts.iter().map(|part| part.parse().ok()).collect::<Option<Vec<u32>>>()?;
    let date = |month, day| NaiveDate::from_ymd_opt(numbers[0] as i32, month, day);
    let midnight = |date: NaiveDate| date.and_hms_opt(0, 0, 0);
    let next: NaiveDateTime = match numbers[1..] {
        [] => midnight(date(1, 1)?.checked_add_months(Months::new(12))?)?,
        [month] => midnight(date(month, 1)?.checked_add_months(Months::new(1))?)?,
        [month, day] => midnight(date(month, day)?.checked_add_days(Days::new(1))?)?,
        [month, day, hour, minute] => date(month, day)?.and_hms_opt(hour, minute, 0)? + TimeDelta::minutes(1),
        _ => return None,
    };
    // 夏時間の切り替わりで存在しない時刻は、1 時間後として扱う
    let next = Local
        .from_local_datetime(&next)
        .earliest()
        .or_else(|| Local.from_local_datetime(&(next + TimeDelta::hours(1))).earliest())?;
    Some(next.timestamp() - 1)
}

/// 日本語入力のままでも打てるように全角を半角にし、日時に使わない文字を捨てる。
pub fn normalize(c: char) -> Option<char> {
    match c {
        '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32),
        'ー' | '－' | '−' => Some('-'),
        '／' | '・' => Some('/'),
        '：' => Some(':'),
        '\u{3000}' => Some(' '),
        '0'..='9' | '-' | '/' | ':' | ' ' => Some(c),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_each_precision() {
        let end = |text| parse_end(text).map(format);
        assert_eq!(end("2024").unwrap(), "2024-12-31 23:59");
        assert_eq!(end("2024-02").unwrap(), "2024-02-29 23:59");
        assert_eq!(end("2024/5/1").unwrap(), "2024-05-01 23:59");
        assert_eq!(end("20240510").unwrap(), "2024-05-10 23:59");
        assert_eq!(end("2024-05-10 13:45").unwrap(), "2024-05-10 13:45");
        assert_eq!(end("202405101345").unwrap(), "2024-05-10 13:45");
    }

    #[test]
    fn rejects_invalid_input() {
        for text in ["", "abc", "24-05-10", "2024-13", "2024-02-30", "20245", "2024-05-10 13", "99999999999999"] {
            assert_eq!(parse_end(text), None, "{text}");
        }
    }

    #[test]
    fn normalizes_full_width_input() {
        let text: String = "２０２４ー０５－10　１３：４５年a".chars().filter_map(super::normalize).collect();
        assert_eq!(text, "2024-05-10 13:45");
    }
}
