//! A save record's time as the Load Game page shows it
//! (`filetime_to_wstring`, `common_misc.cpp`): the `FILETIME` turned into
//! its calendar fields (`FileTimeToSystemTime`, which applies no time
//! zone), then the system locale's short date, one space and its 24-hour
//! time without seconds (`GetDateFormatA(LOCALE_SYSTEM_DEFAULT,
//! DATE_SHORTDATE)`, `GetTimeFormatA(LOCALE_SYSTEM_DEFAULT,
//! TIME_NOSECONDS | TIME_NOTIMEMARKER | TIME_FORCE24HOURFORMAT)`, widened
//! byte by byte as `mbstowcs` does in the "C" locale). Off Windows the
//! date and time take a fixed `M/D/YYYY HH:MM` form (divergence D1301).

/// The calendar fields of a `FILETIME` (`SYSTEMTIME`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CivilTime {
    pub year: u16,
    pub month: u16,
    /// 0 for Sunday.
    pub day_of_week: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub milliseconds: u16,
}

/// 100-nanosecond intervals per millisecond and per day.
const TICKS_PER_MS: u64 = 10_000;
const MS_PER_DAY: u64 = 86_400_000;
/// Days from 1601-01-01 (a Monday) to 1970-01-01.
const DAYS_1601_TO_1970: i64 = 134_774;

impl CivilTime {
    /// `FileTimeToSystemTime`: the fields of the 100-nanosecond intervals
    /// since 1601-01-01 00:00; `None` for a time at or past 2^63, which
    /// the call refuses.
    #[must_use]
    pub fn from_filetime(ticks: u64) -> Option<CivilTime> {
        if ticks >= 1 << 63 {
            return None;
        }
        let ms = ticks / TICKS_PER_MS;
        let days = ms / MS_PER_DAY;
        let in_day = ms % MS_PER_DAY;
        // The civil date of a day count from 1970 (Hinnant's algorithm).
        let z = i64::try_from(days).ok()? - DAYS_1601_TO_1970 + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = yoe + era * 400 + i64::from(month <= 2);
        let field = |v: u64| u16::try_from(v).unwrap_or(0);
        Some(CivilTime {
            year: u16::try_from(year).ok()?,
            month: u16::try_from(month).ok()?,
            // 1601-01-01 was a Monday.
            day_of_week: field((days + 1) % 7),
            day: u16::try_from(day).ok()?,
            hour: field(in_day / 3_600_000),
            minute: field(in_day / 60_000 % 60),
            second: field(in_day / 1000 % 60),
            milliseconds: field(in_day % 1000),
        })
    }

    /// The fixed form off Windows: `M/D/YYYY` and `HH:MM`.
    #[must_use]
    pub fn fixed_date_time(&self) -> (String, String) {
        (
            format!("{}/{}/{}", self.month, self.day, self.year),
            format!("{:02}:{:02}", self.hour, self.minute),
        )
    }
}

/// `filetime_to_wstring` of the `FILETIME` `(low, high)`: empty for a zero
/// time; else the date, one space and the time.
#[must_use]
pub fn filetime_to_wstring(low: u32, high: u32) -> Vec<u16> {
    if low == 0 && high == 0 {
        return Vec::new();
    }
    let ticks = (u64::from(high) << 32) | u64::from(low);
    let civil = CivilTime::from_filetime(ticks).unwrap_or_default();
    let (date, time) = locale_date_time(&civil);
    let mut text: Vec<u16> = date.iter().map(|&b| u16::from(b)).collect();
    text.push(u16::from(b' '));
    text.extend(time.iter().map(|&b| u16::from(b)));
    text
}

#[cfg(windows)]
fn locale_date_time(civil: &CivilTime) -> (Vec<u8>, Vec<u8>) {
    crate::platform::locale::short_date_time(civil)
}

#[cfg(not(windows))]
fn locale_date_time(civil: &CivilTime) -> (Vec<u8>, Vec<u8>) {
    let (date, time) = civil.fixed_date_time();
    (date.into_bytes(), time.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `FILETIME` ticks of a UTC date and time.
    fn ticks(days_since_1601: u64, h: u64, m: u64, s: u64) -> u64 {
        ((days_since_1601 * 86_400 + h * 3600 + m * 60 + s) * 1000) * TICKS_PER_MS
    }

    #[test]
    fn the_calendar_fields_of_a_filetime() {
        // 1601-01-01 00:00, a Monday.
        let t = CivilTime::from_filetime(0).unwrap();
        assert_eq!((t.year, t.month, t.day, t.day_of_week), (1601, 1, 1, 1));
        // 1970-01-01 12:34:56, a Thursday.
        let t = CivilTime::from_filetime(ticks(134_774, 12, 34, 56)).unwrap();
        assert_eq!(
            (
                t.year,
                t.month,
                t.day,
                t.hour,
                t.minute,
                t.second,
                t.day_of_week
            ),
            (1970, 1, 1, 12, 34, 56, 4)
        );
        // 2004-02-29, a leap day (a Sunday): 147 251 days after 1601.
        let t = CivilTime::from_filetime(ticks(147_251, 23, 59, 0)).unwrap();
        assert_eq!(
            (t.year, t.month, t.day, t.hour, t.minute, t.day_of_week),
            (2004, 2, 29, 23, 59, 0)
        );
        assert_eq!(CivilTime::from_filetime(1 << 63), None);
    }

    #[test]
    fn a_zero_time_is_empty_and_another_is_date_space_time() {
        assert!(filetime_to_wstring(0, 0).is_empty());
        let t = ticks(134_774, 9, 5, 0);
        let text = filetime_to_wstring((t & 0xffff_ffff) as u32, (t >> 32) as u32);
        let text = String::from_utf16(&text).unwrap();
        #[cfg(not(windows))]
        assert_eq!(text, "1/1/1970 09:05");
        #[cfg(windows)]
        assert!(text.contains(' '), "{text}");
    }
}
