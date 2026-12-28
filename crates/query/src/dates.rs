use chrono::{DateTime, Datelike, Duration, NaiveDate, SecondsFormat, Utc};

fn midnight(date: NaiveDate) -> DateTime<Utc> {
    date.and_hms_opt(0, 0, 0).unwrap().and_utc()
}

pub(crate) fn function(name: &str, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    match name.to_ascii_lowercase().as_str() {
        "now" => Some(now),
        "startofweek" => {
            let days = now.weekday().num_days_from_monday();
            now.date_naive()
                .checked_sub_signed(Duration::days(days.into()))
                .map(midnight)
        }
        "startofmonth" => now.date_naive().with_day(1).map(midnight),
        _ => None,
    }
}

pub(crate) fn literal(value: &str, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    if value.starts_with(['-', '+']) {
        let (amount, unit) = value.split_at_checked(value.len() - 1)?;
        let unit_seconds = match unit {
            "h" => 3600,
            "d" => 86400,
            "w" => 604800,
            _ => return None,
        };
        let seconds = amount.parse::<i64>().ok()?.checked_mul(unit_seconds)?;
        return now.checked_add_signed(Duration::try_seconds(seconds)?);
    }
    if value.len() == 10 {
        return NaiveDate::parse_from_str(value, "%Y-%m-%d")
            .ok()
            .map(midnight);
    }
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|dt| dt.to_utc())
}

pub(crate) fn timestamp(dt: DateTime<Utc>) -> Option<String> {
    // Four-digit years guarantee the same chronological and lexical order.
    (1..=9999)
        .contains(&dt.year())
        .then(|| dt.to_rfc3339_opts(SecondsFormat::Millis, true))
}
