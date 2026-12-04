//! The system locale's date and time text (`GetDateFormatA`,
//! `GetTimeFormatA`), as `filetime_to_wstring` asks it of the save
//! records' times ([`crate::text::time`]).

use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::{GetDateFormatA, GetTimeFormatA};
use windows::core::PCSTR;

use crate::text::time::CivilTime;

/// `LOCALE_SYSTEM_DEFAULT`.
const LOCALE_SYSTEM_DEFAULT: u32 = 0x400;
/// `DATE_SHORTDATE`.
const DATE_SHORTDATE: u32 = 1;
/// `TIME_NOSECONDS | TIME_NOTIMEMARKER | TIME_FORCE24HOURFORMAT`.
const TIME_FLAGS: u32 = 0xe;
/// The reference's buffers (`char[0x40]`).
const TEXT_BYTES: usize = 0x40;

/// The system locale's short date and its 24-hour time without seconds of
/// `civil`, each up to its terminator; a call that fails gives an empty
/// text.
#[must_use]
pub fn short_date_time(civil: &CivilTime) -> (Vec<u8>, Vec<u8>) {
    let st = SYSTEMTIME {
        wYear: civil.year,
        wMonth: civil.month,
        wDayOfWeek: civil.day_of_week,
        wDay: civil.day,
        wHour: civil.hour,
        wMinute: civil.minute,
        wSecond: civil.second,
        wMilliseconds: civil.milliseconds,
    };
    let text = |buffer: &[u8], written: i32| {
        let length = usize::try_from(written).unwrap_or(0).min(buffer.len());
        let text = &buffer[..length];
        let end = text.iter().position(|&b| b == 0).unwrap_or(text.len());
        text[..end].to_vec()
    };
    let mut time = [0u8; TEXT_BYTES];
    // SAFETY: a valid SYSTEMTIME, no format string and a live buffer whose
    // length bounds the copy.
    let written = unsafe {
        GetTimeFormatA(
            LOCALE_SYSTEM_DEFAULT,
            TIME_FLAGS,
            Some(&raw const st),
            PCSTR::null(),
            Some(&mut time),
        )
    };
    let time = text(&time, written);
    let mut date = [0u8; TEXT_BYTES];
    // SAFETY: as above.
    let written = unsafe {
        GetDateFormatA(
            LOCALE_SYSTEM_DEFAULT,
            DATE_SHORTDATE,
            Some(&raw const st),
            PCSTR::null(),
            Some(&mut date),
        )
    };
    (text(&date, written), time)
}
