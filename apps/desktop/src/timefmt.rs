//! Labels for history rows.

use chrono::{DateTime, Local, NaiveDate, TimeZone};

pub fn local(ms: i64) -> Option<DateTime<Local>> {
    Local.timestamp_millis_opt(ms).single()
}

/// "14:05"
pub fn clock(ms: i64) -> String {
    local(ms)
        .map(|t| t.format("%H:%M").to_string())
        .unwrap_or_default()
}

/// "Today", "Yesterday", or "Monday 14 December 2026".
pub fn day_label(ms: i64, today: NaiveDate) -> String {
    let Some(t) = local(ms) else {
        return String::new();
    };
    let d = t.date_naive();
    if d == today {
        "Today".into()
    } else if Some(d) == today.pred_opt() {
        "Yesterday".into()
    } else {
        t.format("%A %-d %B %Y").to_string()
    }
}

/// Start of the local day containing `ms`, in ms.
pub fn start_of_today_ms() -> i64 {
    let now = Local::now();
    now.date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|n| Local.from_local_datetime(&n).single())
        .map(|t| t.timestamp_millis())
        .unwrap_or_else(|| now.timestamp_millis() - 86_400_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn day_labels() {
        let now = Local::now();
        let today = now.date_naive();
        let ms = now.timestamp_millis();
        assert_eq!(day_label(ms, today), "Today");
        assert_eq!(day_label(ms - 86_400_000, today), "Yesterday");
        assert!(!day_label(ms - 10 * 86_400_000, today).is_empty());
    }
}
