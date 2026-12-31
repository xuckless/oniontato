//! Small pieces of wording shared by the screens.

/// "now", "5 m", "3 h", "2 d", else the date (UTC). Both times in milliseconds since 1970.
pub fn ago(then_ms: i64, now_ms: i64) -> String {
    let seconds = now_ms.saturating_sub(then_ms).max(0) / 1000;
    match seconds {
        0..60 => "now".to_owned(),
        60..3600 => format!("{} m", seconds / 60),
        3600..86_400 => format!("{} h", seconds / 3600),
        86_400..604_800 => format!("{} d", seconds / 86_400),
        _ => date(then_ms),
    }
}

/// `2026-12-30`, in UTC.
pub fn date(ms: i64) -> String {
    // Howard Hinnant's civil-from-days.
    let days = ms.div_euclid(86_400_000) + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// `HH:MM`, in UTC.
pub fn clock(ms: i64) -> String {
    let seconds = ms.div_euclid(1000).rem_euclid(86_400);
    format!("{:02}:{:02}", seconds / 3600, seconds / 60 % 60)
}

/// "512 B", "1.5 KB", "20 MB".
pub fn bytes(count: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if count < 1024 {
        return format!("{count} B");
    }
    let mut value = count as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    let text = format!("{value:.1}");
    format!("{} {}", text.trim_end_matches(".0"), UNITS[unit])
}

/// The 60-digit safety number in groups of five, four groups to a line.
pub fn safety_lines(number: &str) -> Vec<String> {
    let digits: Vec<char> = number.chars().filter(char::is_ascii_digit).collect();
    let groups: Vec<String> = digits
        .chunks(5)
        .map(|group| group.iter().collect())
        .collect();
    groups.chunks(4).map(|line| line.join(" ")).collect()
}

/// What the header says about who can read a conversation.
pub fn encryption_words(server_readable: bool) -> &'static str {
    if server_readable {
        "Server-readable"
    } else {
        "Encrypted"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_clocks() {
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(1_798_588_800_000), "2026-12-30");
        assert_eq!(clock(3_660_000), "01:01");
    }

    #[test]
    fn ages() {
        let now = 1_798_588_800_000;
        assert_eq!(ago(now - 5_000, now), "now");
        assert_eq!(ago(now - 120_000, now), "2 m");
        assert_eq!(ago(now - 7_200_000, now), "2 h");
        assert_eq!(ago(now + 5_000, now), "now");
    }

    #[test]
    fn sizes() {
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(1536), "1.5 KB");
        assert_eq!(bytes(20 * 1024 * 1024), "20 MB");
    }

    #[test]
    fn safety_number_is_grouped() {
        let lines = safety_lines("123456789012345678901234567890123456789012345678901234567890");
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "12345 67890 12345 67890");
    }
}
