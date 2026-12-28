// SPDX-License-Identifier: AGPL-3.0-or-later

//! Dates, hours and sizes as the app says them, in its language and in the
//! time zone and the clock of the system.

use std::sync::atomic::{AtomicU8, Ordering};

use app_core::clock::Timestamp;
use gpui_kit::{App, SharedString};
use jiff::tz::TimeZone;
use jiff::{ZonedDateTime, civil::Weekday};

use crate::settings::Clock;
use crate::text::{fill, french};

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const MONTHS_FRENCH: [&str; 12] = [
    "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.",
    "déc.",
];

fn local(at: Timestamp) -> ZonedDateTime {
    jiff::Timestamp::from_millisecond(at)
        .unwrap_or(jiff::Timestamp::UNIX_EPOCH)
        .to_zoned_datetime(TimeZone::system())
}

/// When a note changed: the hour today, the day this week, the date before.
pub fn when(at: Timestamp, now: Timestamp, clock: Clock) -> SharedString {
    said(&local(at), &local(now), twelve_hours(clock))
}

fn said(at: &ZonedDateTime, now: &ZonedDateTime, twelve: bool) -> SharedString {
    /// Six days: the same day of last week reads as its date.
    const WEEK: i64 = 6 * 24 * 60 * 60 * 1000;
    if at.date() == now.date() {
        return hour(at, twelve).into();
    }
    let age = now.timestamp().as_millisecond() - at.timestamp().as_millisecond();
    if age < WEEK {
        return weekday(at.weekday()).into();
    }
    if french() {
        format!("{} {}", at.day(), month(at)).into()
    } else {
        format!("{} {}", month(at), at.day()).into()
    }
}

/// 13:42 and 09:05, but 1:42 PM: a 12-hour clock writes no leading zero.
fn hour(at: &ZonedDateTime, twelve: bool) -> String {
    if !twelve {
        return format!("{:02}:{:02}", at.hour(), at.minute());
    }
    let half = if at.hour() < 12 { "AM" } else { "PM" };
    let hour = (at.hour() + 11) % 12 + 1;
    format!("{hour}:{:02} {half}", at.minute())
}

fn weekday(day: Weekday) -> &'static str {
    let index = usize::from(day.to_monday_zero_offset().unsigned_abs());
    let names = if french() {
        ["lun.", "mar.", "mer.", "jeu.", "ven.", "sam.", "dim."]
    } else {
        ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
    };
    names[index]
}

fn month(at: &ZonedDateTime) -> &'static str {
    let index = usize::from(at.month().unsigned_abs()) - 1;
    if french() {
        MONTHS_FRENCH[index]
    } else {
        MONTHS[index]
    }
}

fn day_of(at: &ZonedDateTime) -> String {
    if french() {
        format!("{} {} {}", at.day(), month(at), at.year())
    } else {
        format!("{} {}, {}", month(at), at.day(), at.year())
    }
}

/// `Dec 28, 2026`
pub fn day(at: Timestamp) -> SharedString {
    day_of(&local(at)).into()
}

/// `Dec 28, 2026, 13:42`
pub fn stamp(at: Timestamp, clock: Clock) -> SharedString {
    let at = local(at);
    format!("{}, {}", day_of(&at), hour(&at, twelve_hours(clock))).into()
}

/// `5 minutes ago`, `yesterday`
pub fn ago(at: Timestamp) -> SharedString {
    since(jiff::Timestamp::now().as_millisecond() - at).into()
}

fn since(age: i64) -> String {
    const STEPS: [(i64, [&str; 2]); 5] = [
        (60, ["second", "seconde"]),
        (60, ["minute", "minute"]),
        (24, ["hour", "heure"]),
        (30, ["day", "jour"]),
        (12, ["month", "mois"]),
    ];
    let french = french();
    // each step is rounded from the one before it
    let mut value = (age.max(0) + 500) / 1000;
    let mut unit = ["year", "an"];
    for (size, own) in STEPS {
        if value < size {
            unit = own;
            break;
        }
        value = (value + size / 2) / size;
    }
    match (unit[0], value, french) {
        (_, 0, false) => "now".into(),
        (_, 0, true) => "maintenant".into(),
        ("day", 1, false) => "yesterday".into(),
        ("day", 1, true) => "hier".into(),
        (_, 1, false) => format!("1 {} ago", unit[0]),
        (_, _, false) => format!("{value} {}s ago", unit[0]),
        (_, 1, true) => format!("il y a 1 {}", unit[1]),
        ("month", _, true) => format!("il y a {value} mois"),
        (_, _, true) => format!("il y a {value} {}s", unit[1]),
    }
}

/// `by / size`, to the nearest.
fn nearest(by: i64, size: i64) -> i64 {
    by.saturating_add(size / 2) / size
}

/// `15 minutes`, `3 hours`, `31 days`, whichever way the time goes.
pub fn duration(ms: i64) -> SharedString {
    length(ms, french()).into()
}

fn length(ms: i64, french: bool) -> String {
    let minutes = nearest(ms.saturating_abs(), 60_000);
    let (number, unit) = if minutes < 120 {
        (minutes, ["minute", "minute"])
    } else if minutes < 48 * 60 {
        (nearest(minutes, 60), ["hour", "heure"])
    } else {
        (nearest(minutes, 24 * 60), ["day", "jour"])
    };
    let one = number == 1 || french && number == 0;
    let end = if one { "" } else { "s" };
    format!("{number} {}{end}", unit[usize::from(french)])
}

/// `12 of 340 MB`: how much of a file moved, in the unit of the whole.
#[expect(clippy::cast_precision_loss, reason = "it is said with two digits")]
pub fn bytes_of(done: u64, total: u64) -> SharedString {
    let mut size = 1.;
    while size < 1024_f64.powi(4) && total as f64 / size >= 1024. {
        size *= 1024.;
    }
    let whole = total as f64 / size;
    let part = if size > 1. {
        digits(done as f64 / size, whole < 10.)
    } else {
        done.to_string()
    };
    fill(
        "files.progress",
        &[("done", &part), ("total", &bytes(total))],
    )
}

/// `12`, `1.5`
fn digits(value: f64, decimal: bool) -> String {
    if !decimal {
        return format!("{value:.0}");
    }
    let said = format!("{value:.1}").trim_end_matches(".0").to_owned();
    if french() {
        said.replace('.', ",")
    } else {
        said
    }
}

/// `33 bytes`, `12 MB`, `1.5 GB`
#[expect(clippy::cast_precision_loss, reason = "it is said with two digits")]
pub fn bytes(size: u64) -> SharedString {
    let french = french();
    if size < 1024 {
        let word = match (french, size) {
            (true, 0 | 1) => "octet",
            (true, _) => "octets",
            (false, 1) => "byte",
            (false, _) => "bytes",
        };
        return format!("{size} {word}").into();
    }
    let units = if french {
        ["ko", "Mo", "Go", "To"]
    } else {
        ["kB", "MB", "GB", "TB"]
    };
    let mut value = size as f64 / 1024.;
    let mut unit = 0;
    while value >= 1024. && unit + 1 < units.len() {
        value /= 1024.;
        unit += 1;
    }
    format!("{} {}", digits(value, value < 10.), units[unit]).into()
}

/// Whether hours are said as 1 PM. The language of the app does not decide
/// it: in English on a system with 24 hours, it is 13:00.
fn twelve_hours(clock: Clock) -> bool {
    match clock {
        Clock::TwentyFour => false,
        Clock::Twelve => true,
        Clock::System => match SYSTEM.load(Ordering::Relaxed) {
            UNKNOWN => {
                let twelve = system_twelve();
                SYSTEM.store(u8::from(twelve), Ordering::Relaxed);
                twelve
            }
            known => known == 1,
        },
    }
}

/// What the system said last: 1 for 1 PM, 0 for 13:00.
static SYSTEM: AtomicU8 = AtomicU8::new(UNKNOWN);
const UNKNOWN: u8 = 2;

/// Asks the system again, which may have been set otherwise meanwhile.
pub fn ask_system(cx: &App) {
    let asked = cx.background_executor().spawn(async { system_twelve() });
    cx.spawn(async move |cx| {
        let twelve = u8::from(asked.await);
        if SYSTEM.swap(twelve, Ordering::Relaxed) != twelve {
            cx.update(App::refresh_windows);
        }
    })
    .detach();
}

fn system_twelve() -> bool {
    system().map_or_else(
        || {
            // the few places that say 1 PM in writing
            let place = sys_locale::get_locale().unwrap_or_default();
            ["US", "CA", "AU", "NZ", "PH", "IN"]
                .iter()
                .any(|country| place.starts_with("en") && place.contains(country))
        },
        |full| !full,
    )
}

/// Whether the system shows 24 hours, `None` when it does not say.
#[cfg(windows)]
fn system() -> Option<bool> {
    use windows::Globalization::DateTimeFormatting::DateTimeFormatter;
    let clock = DateTimeFormatter::ShortTime().ok()?.Clock().ok()?;
    match clock.to_string_lossy().as_str() {
        "24HourClock" => Some(true),
        "12HourClock" => Some(false),
        _ => None,
    }
}

/// Whether the system shows 24 hours, `None` when it does not say.
#[cfg(not(windows))]
fn system() -> Option<bool> {
    let out = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "clock-format"])
        .output()
        .ok()?;
    match String::from_utf8_lossy(&out.stdout)
        .trim()
        .trim_matches('\'')
    {
        "24h" => Some(true),
        "12h" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> ZonedDateTime {
        text.parse::<jiff::civil::DateTime>()
            .unwrap()
            .to_zoned_datetime(TimeZone::UTC)
            .unwrap()
    }

    #[test]
    fn a_note_says_when_it_changed() {
        let now = at("2026-12-28T15:00");
        assert_eq!(said(&at("2026-12-28T09:05"), &now, false), "09:05");
        assert_eq!(said(&at("2026-12-28T13:42"), &now, true), "1:42 PM");
        assert_eq!(said(&at("2026-12-28T00:10"), &now, true), "12:10 AM");
        assert_eq!(said(&at("2026-12-27T23:59"), &now, false), "Sun");
        assert_eq!(said(&at("2026-12-23T10:00"), &now, false), "Wed");
        assert_eq!(said(&at("2026-12-21T10:00"), &now, false), "Dec 21");
    }

    #[test]
    fn how_long_ago_is_said_in_one_unit() {
        const SECOND: i64 = 1000;
        const MINUTE: i64 = 60 * SECOND;
        const DAY: i64 = 24 * 60 * MINUTE;
        for (age, said) in [
            (-SECOND, "now"),
            (200, "now"),
            (SECOND, "1 second ago"),
            (5 * MINUTE, "5 minutes ago"),
            (59 * MINUTE + 50 * SECOND, "1 hour ago"),
            (23 * 60 * MINUTE, "23 hours ago"),
            (DAY, "yesterday"),
            (3 * DAY, "3 days ago"),
            (60 * DAY, "2 months ago"),
            (800 * DAY, "2 years ago"),
        ] {
            assert_eq!(since(age), said);
        }
    }

    #[test]
    fn sizes_are_short() {
        assert_eq!(bytes(1), "1 byte");
        assert_eq!(bytes(33), "33 bytes");
        assert_eq!(bytes(12 * 1024 * 1024), "12 MB");
        assert_eq!(bytes(1536 * 1024 * 1024), "1.5 GB");
        assert_eq!(bytes(2048), "2 kB");
        assert_eq!(bytes_of(12 << 20, 340 << 20), "12 of 340 MB");
        assert_eq!(bytes_of(512 << 10, 3 << 20), "0.5 of 3 MB");
        assert_eq!(bytes_of(0, 900), "0 of 900 bytes");
        assert_eq!(bytes_of(2048, 2048), "2 of 2 kB");
    }

    const MINUTE: i64 = 60_000;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;

    #[test]
    fn a_length_of_time_is_rounded() {
        for (ms, english, french) in [
            (15 * MINUTE + 20_000, "15 minutes", "15 minutes"),
            (-MINUTE, "1 minute", "1 minute"),
            (119 * MINUTE, "119 minutes", "119 minutes"),
            (3 * HOUR + 10 * MINUTE, "3 hours", "3 heures"),
            (-31 * DAY, "31 days", "31 jours"),
        ] {
            assert_eq!(length(ms, false), english);
            assert_eq!(length(ms, true), french);
        }
    }
}
