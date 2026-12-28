// SPDX-License-Identifier: AGPL-3.0-or-later

//! Dates as exports write them. Apps write them for people in as many ways
//! as there are apps, and browsers read nearly all of them: this reads what
//! Chrome's `Date.parse` reads, by its rules, so an export gives the dates
//! it always gave.

use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz::TimeZone;

use crate::text::{is_space, re, trim};

const SECOND: i64 = 1000;
const DAY: i64 = 24 * 60 * 60 * SECOND;

/// A day and an hour nobody checked: month 13 is January of the next year,
/// as in JavaScript's `Date`.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Moment {
    pub year: i64,
    /// 1 to 12.
    pub month: i64,
    pub day: i64,
    pub hour: i64,
    pub minute: i64,
    pub second: i64,
    pub millis: i64,
}

impl Moment {
    /// The numbers of a date, from the year down. What is not there is 0,
    /// and a year of two digits is one of the last century.
    pub fn of(numbers: &[i64]) -> Self {
        let at = |index: usize| numbers.get(index).copied().unwrap_or(0);
        Self {
            year: match at(0) {
                year @ 0..100 => year + 1900,
                year => year,
            },
            month: at(1),
            day: at(2),
            hour: at(3),
            minute: at(4),
            second: at(5),
            millis: at(6),
        }
    }

    /// Milliseconds since 1970 if the date is one of UTC.
    pub fn utc(self) -> Option<i64> {
        let months = self.year * 12 + self.month - 1;
        let (year, month) = (months.div_euclid(12), months.rem_euclid(12) + 1);
        let first = DateTime::new(
            i16::try_from(year).ok()?,
            i8::try_from(month).ok()?,
            1,
            0,
            0,
            0,
            0,
        )
        .ok()?;
        let first = TimeZone::UTC.to_timestamp(first).ok()?.as_millisecond();
        let minutes = self.hour * 60 + self.minute;
        let of_day = (minutes * 60 + self.second) * SECOND + self.millis;
        Some(first + (self.day - 1) * DAY + of_day)
    }

    /// Milliseconds since 1970 if the date is one of this device's zone.
    pub fn local(self) -> Option<i64> {
        let clock = Timestamp::from_millisecond(self.utc()?).ok()?;
        let clock = TimeZone::UTC.to_datetime(clock);
        let there = TimeZone::system().to_ambiguous_timestamp(clock);
        Some(there.compatible().ok()?.as_millisecond())
    }
}

/// A clock time read as UTC, taken for one of this device's zone: a zip does
/// not say which it is of, and that is the likeliest.
pub(crate) fn here(clock: i64) -> i64 {
    Timestamp::from_millisecond(clock).map_or(clock, |at| {
        clock - i64::from(TimeZone::system().to_offset(at).seconds()) * SECOND
    })
}

/// A date of front matter or of an export.
pub(crate) fn parse(text: &str) -> Option<i64> {
    let text = trim(text);
    if text.is_empty() {
        return None;
    }
    let numbers = |found: regex::Captures| -> Vec<i64> {
        let groups = found.iter().skip(1).flatten();
        groups.filter_map(|g| g.as_str().parse().ok()).collect()
    };
    // 20250115T103000Z of Evernote, 20250115103000 of Zettlr
    let compact = re!(r"^(\d{4})(\d{2})(\d{2})T?(\d{2})(\d{2})(\d{2})Z?$");
    if let Some(found) = compact.captures(text) {
        return Moment::of(&numbers(found)).utc();
    }
    // a date alone is that day at midnight here, as people mean it
    if let Some(found) = re!(r"^(\d{4})-(\d{2})-(\d{2})$").captures(text) {
        return Moment::of(&numbers(found)).local();
    }
    any(&re!(r"^(\d{4}-\d{2}-\d{2}) (\d)").replace(text, "${1}T${2}"))
}

/// A date in any of the ways a browser reads.
pub(crate) fn any(text: &str) -> Option<i64> {
    let mut tokens = Tokens::new(text);
    let mut found = Found::default();
    match found.iso(&mut tokens) {
        Iso::Whole => {}
        Iso::Broken => return None,
        Iso::Not(next) => found.loose(next, &mut tokens)?,
    }
    found.done()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token {
    /// With how many digits it was written.
    Number(i64, usize),
    Sign(char),
    Word(Word),
    Space,
    Other,
    End,
}

/// What the first three letters of a word say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Word {
    Month(i64),
    /// The hours it adds.
    Half(i64),
    /// Hours from UTC.
    Zone(i64),
    /// `Z`, the zone of UTC.
    Zulu,
    /// The `T` between a day and its hour.
    Time,
    Unknown,
}

fn word(text: &str) -> Word {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let start: String = text
        .chars()
        .take(3)
        .collect::<String>()
        .to_ascii_lowercase();
    if let Some(month) = MONTHS.iter().position(|name| *name == start) {
        return Word::Month(i64::try_from(month).unwrap_or(0) + 1);
    }
    // only months are known by their start
    if text.chars().count() > 3 {
        return Word::Unknown;
    }
    match start.as_str() {
        "am" => Word::Half(0),
        "pm" => Word::Half(12),
        "ut" | "utc" | "gmt" => Word::Zone(0),
        "z" => Word::Zulu,
        "edt" => Word::Zone(-4),
        "est" | "cdt" => Word::Zone(-5),
        "cst" | "mdt" => Word::Zone(-6),
        "mst" | "pdt" => Word::Zone(-7),
        "pst" => Word::Zone(-8),
        "t" => Word::Time,
        _ => Word::Unknown,
    }
}

struct Tokens<'a> {
    rest: &'a str,
    next: Token,
}

impl<'a> Tokens<'a> {
    fn new(text: &'a str) -> Self {
        let mut tokens = Self {
            rest: text,
            next: Token::End,
        };
        tokens.next = tokens.read();
        tokens
    }

    fn cut(&mut self, end: impl Fn(char) -> bool) -> &'a str {
        let at = self.rest.find(end).unwrap_or(self.rest.len());
        let (taken, rest) = self.rest.split_at(at);
        self.rest = rest;
        taken
    }

    fn read(&mut self) -> Token {
        let Some(first) = self.rest.chars().next() else {
            return Token::End;
        };
        if first.is_ascii_digit() {
            let digits = self.cut(|c| !c.is_ascii_digit());
            // past nine digits the rest says nothing more
            let said = digits.trim_start_matches('0');
            let number = said[..said.len().min(9)].parse().unwrap_or(0);
            return Token::Number(number, digits.len());
        }
        if is_space(first) {
            self.cut(|c| !is_space(c));
            return Token::Space;
        }
        if first >= 'A' {
            return Token::Word(word(self.cut(|c| c < 'A' || is_space(c))));
        }
        self.rest = &self.rest[first.len_utf8()..];
        match first {
            '(' => {
                let mut open = 1;
                while open > 0
                    && let Some(letter) = self.rest.chars().next()
                {
                    self.rest = &self.rest[letter.len_utf8()..];
                    match letter {
                        '(' => open += 1,
                        ')' => open -= 1,
                        _ => {}
                    }
                }
                Token::Other
            }
            ':' | '-' | '+' | '.' | ')' => Token::Sign(first),
            _ => Token::Other,
        }
    }

    fn take(&mut self) -> Token {
        let next = self.read();
        std::mem::replace(&mut self.next, next)
    }

    fn skip(&mut self, sign: char) -> bool {
        let there = self.next == Token::Sign(sign);
        if there {
            self.take();
        }
        there
    }

    /// The number that comes if it has `digits` digits and is one of `range`.
    fn fixed(&mut self, digits: usize, range: std::ops::RangeInclusive<i64>) -> Option<i64> {
        match self.next {
            Token::Number(number, length) if length == digits && range.contains(&number) => {
                self.take();
                Some(number)
            }
            _ => None,
        }
    }
}

/// How the start of a text went as a date of ISO 8601.
enum Iso {
    Whole,
    /// It is one, and wrong.
    Broken,
    /// It is something else, which goes on with this.
    Not(Token),
}

/// The parts of a date found so far.
#[derive(Default)]
struct Found {
    iso: bool,
    days: Vec<i64>,
    month: Option<i64>,
    times: Vec<i64>,
    half: Option<i64>,
    /// Which side of UTC, its hours and its minutes.
    sign: Option<i64>,
    zone_hour: Option<i64>,
    zone_minute: Option<i64>,
}

/// The first three digits after a point: thousandths of a second.
fn thousandths(token: Token) -> Option<i64> {
    let Token::Number(number, length) = token else {
        return None;
    };
    Some(match length {
        1 => number * 100,
        2 => number * 10,
        3 => number,
        // the digits past nine were not kept
        length => number / 10_i64.pow(u32::try_from(length.min(9)).unwrap_or(9) - 3),
    })
}

impl Found {
    fn zone(&mut self, hours: i64) {
        self.sign = Some(if hours < 0 { -1 } else { 1 });
        self.zone_hour = Some(hours.abs());
        self.zone_minute = Some(0);
    }

    fn iso(&mut self, tokens: &mut Tokens) -> Iso {
        if let sign @ Token::Sign('+' | '-') = tokens.next {
            tokens.take();
            let Some(year) = tokens.fixed(6, 0..=i64::MAX) else {
                return Iso::Not(sign);
            };
            let past = sign == Token::Sign('-');
            if past && year == 0 {
                return Iso::Not(sign);
            }
            self.days.push(if past { -year } else { year });
        } else if let Some(year) = tokens.fixed(4, 0..=i64::MAX) {
            self.days.push(year);
        } else {
            return Iso::Not(tokens.take());
        }
        for most in [12, 31] {
            if !tokens.skip('-') {
                break;
            }
            let Some(number) = tokens.fixed(2, 1..=most) else {
                return Iso::Not(tokens.take());
            };
            self.days.push(number);
        }
        if tokens.next == Token::Word(Word::Time) {
            tokens.take();
            if self.iso_time(tokens).is_none() || tokens.next != Token::End {
                return Iso::Broken;
            }
        } else if tokens.next != Token::End {
            return Iso::Not(tokens.take());
        }
        // a day alone is one of UTC, one with an hour is one of here
        if self.sign.is_none() && self.times.is_empty() {
            self.zone(0);
        }
        self.iso = true;
        Iso::Whole
    }

    fn iso_time(&mut self, tokens: &mut Tokens) -> Option<()> {
        let hour = tokens.fixed(2, 0..=24)?;
        // midnight can be the end of a day
        let most = if hour == 24 { 0 } else { 59 };
        self.times.push(hour);
        if !tokens.skip(':') {
            return None;
        }
        self.times.push(tokens.fixed(2, 0..=most)?);
        if tokens.skip(':') {
            self.times.push(tokens.fixed(2, 0..=most)?);
            if tokens.skip('.') {
                let thousandths = thousandths(tokens.take())?;
                if hour == 24 && thousandths > 0 {
                    return None;
                }
                self.times.push(thousandths);
            }
        }
        match tokens.next {
            Token::Word(Word::Zulu) => {
                tokens.take();
                self.zone(0);
            }
            Token::Sign(sign @ ('+' | '-')) => {
                tokens.take();
                self.sign = Some(if sign == '-' { -1 } else { 1 });
                if let Some(both) = tokens.fixed(4, 0..=2359) {
                    self.zone_hour = Some(both / 100);
                    self.zone_minute = Some(both % 100).filter(|minute| *minute < 60);
                    self.zone_minute?;
                } else {
                    self.zone_hour = Some(tokens.fixed(2, 0..=23)?);
                    if !tokens.skip(':') {
                        return None;
                    }
                    self.zone_minute = Some(tokens.fixed(2, 0..=59)?);
                }
            }
            _ => {}
        }
        Some(())
    }

    /// Whether `number` can be the next part of the hour being read.
    fn expects(&self, number: i64) -> bool {
        match self.times.len() {
            1 | 2 => (0..60).contains(&number),
            3 => (0..1000).contains(&number),
            _ => false,
        }
    }

    /// Adds the last part of an hour.
    fn last_time(&mut self, number: i64) {
        self.times.push(number);
        self.times.resize(4, 0);
    }

    fn add_time(&mut self, number: i64) -> Option<()> {
        (self.times.len() < 4).then(|| self.times.push(number))
    }

    /// Reads on in any order: words before the first number are passed
    /// over, and so is what brackets hold.
    fn loose(&mut self, first: Token, tokens: &mut Tokens) -> Option<()> {
        let mut any_number = !self.days.is_empty();
        let mut token = first;
        while token != Token::End {
            match token {
                Token::Number(number, _) => {
                    any_number = true;
                    self.number(number, tokens)?;
                }
                Token::Word(Word::Half(hours)) if !self.times.is_empty() => self.half = Some(hours),
                Token::Word(Word::Month(month)) => {
                    self.month = Some(month);
                    tokens.skip('-');
                }
                Token::Word(Word::Zone(hours)) if any_number => self.zone(hours),
                Token::Word(Word::Zulu) if any_number => self.zone(0),
                Token::Word(_) => {
                    // a word nobody knows, or a number stuck to one
                    if any_number || matches!(tokens.next, Token::Number(..)) {
                        return None;
                    }
                }
                Token::Sign(sign @ ('+' | '-')) if self.at_utc() || !self.times.is_empty() => {
                    any_number = true;
                    self.offset(sign, tokens)?;
                }
                Token::Sign('+' | '-' | ')') if any_number => return None,
                _ => {}
            }
            token = tokens.take();
        }
        Some(())
    }

    fn at_utc(&self) -> bool {
        self.zone_hour == Some(0) && self.zone_minute == Some(0)
    }

    fn number(&mut self, number: i64, tokens: &mut Tokens) -> Option<()> {
        if tokens.skip(':') {
            if tokens.skip(':') {
                if !self.times.is_empty() {
                    return None;
                }
                self.times.extend([number, 0]);
            } else {
                self.add_time(number)?;
                tokens.skip('.');
            }
        } else if tokens.next == Token::Sign('.') && self.expects(number) {
            tokens.take();
            self.times.push(number);
            let last = thousandths(tokens.take())?;
            self.last_time(last);
        } else if self.zone_hour.is_some()
            && self.zone_minute.is_none()
            && (0..60).contains(&number)
        {
            self.zone_minute = Some(number);
        } else if self.expects(number) {
            self.last_time(number);
            let ends = matches!(
                tokens.next,
                Token::End | Token::Space | Token::Word(Word::Zulu) | Token::Sign('+' | '-')
            );
            if !ends {
                return None;
            }
        } else {
            tokens.skip('.');
            if self.days.len() == 3 {
                return None;
            }
            self.days.push(number);
            tokens.skip('-');
        }
        Some(())
    }

    fn offset(&mut self, sign: char, tokens: &mut Tokens) -> Option<()> {
        self.sign = Some(if sign == '-' { -1 } else { 1 });
        let (number, length) = match tokens.next {
            Token::Number(number, length) => {
                tokens.take();
                (number, length)
            }
            _ => (0, 0),
        };
        if tokens.next == Token::Sign(':') {
            self.zone_hour = Some(number);
            self.zone_minute = None;
        } else {
            (self.zone_hour, self.zone_minute) = match length {
                1 | 2 => (Some(number), Some(0)),
                3 | 4 => (Some(number / 100), Some(number % 100)),
                _ => return None,
            };
        }
        Some(())
    }

    fn day(&self) -> Option<(i64, i64, i64)> {
        let is_day = |number: i64| (1..=31).contains(&number);
        let first = *self.days.first()?;
        let at = |index: usize| self.days.get(index).copied().unwrap_or(1);
        let (second, third) = (at(1), at(2));
        let (mut year, month, day) = match self.month {
            Some(month) if is_day(first) => (second, month, first),
            Some(month) => (first, month, second),
            None if self.iso || !is_day(first) => (first, second, third),
            None => (third, first, second),
        };
        if !self.iso {
            year += match year {
                0..50 => 2000,
                50..100 => 1900,
                _ => 0,
            };
        }
        ((1..=12).contains(&month) && is_day(day)).then_some((year, month, day))
    }

    fn done(self) -> Option<i64> {
        let (year, month, day) = self.day()?;
        let at = |index: usize| self.times.get(index).copied().unwrap_or(0);
        let (mut hour, minute, second, millis) = (at(0), at(1), at(2), at(3));
        if let Some(half) = self.half {
            if !(0..=12).contains(&hour) {
                return None;
            }
            hour = hour % 12 + half;
        }
        let midnight = hour == 24 && minute == 0 && second == 0 && millis == 0;
        if !(midnight || hour < 24 && minute < 60 && second < 60 && millis < 1000) {
            return None;
        }
        let moment = Moment {
            year,
            month,
            day,
            hour,
            minute,
            second,
            millis,
        };
        let Some(sign) = self.sign else {
            return moment.local();
        };
        let minutes = self.zone_hour.unwrap_or(0) * 60 + self.zone_minute.unwrap_or(0);
        Some(moment.utc()? - sign * minutes * 60 * SECOND)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(numbers: &[i64]) -> Option<i64> {
        Moment::of(numbers).utc()
    }

    fn local(numbers: &[i64]) -> Option<i64> {
        Moment::of(numbers).local()
    }

    #[test]
    fn the_date_forms_exports_use() {
        assert_eq!(parse("20250115T103000Z"), utc(&[2025, 1, 15, 10, 30]));
        assert_eq!(parse("20250115103000"), utc(&[2025, 1, 15, 10, 30]));
        assert_eq!(parse("2025-01-15T10:30:00Z"), utc(&[2025, 1, 15, 10, 30]));
        assert_eq!(parse("2025-01-15 10:30:00Z"), utc(&[2025, 1, 15, 10, 30]));
        assert_eq!(parse("2025-01-15"), local(&[2025, 1, 15]));
        assert_eq!(parse("not a date"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn the_dates_apps_write_for_people() {
        let morning = local(&[2024, 3, 3, 10, 15]);
        for text in [
            "March 3, 2024 10:15 AM",
            "3 March 2024 10:15",
            "Sunday, 3 Mar 2024, 10:15",
            "2024/03/03 10:15",
            "3/3/2024 10:15:00",
            "2024-03-03T10:15",
        ] {
            assert_eq!(any(text), morning, "{text}");
        }
        assert_eq!(any("March 3, 2024 12:05 am"), local(&[2024, 3, 3, 0, 5]));
        let zoned = utc(&[2024, 3, 3, 8, 15]);
        for text in [
            "Sun, 03 Mar 2024 10:15:00 +0200",
            "2024-03-03T10:15:00.000+02:00",
            "Sun Mar 03 2024 10:15:00 GMT+0200 (Central European Time)",
            "Mar 3 2024 03:15 EST",
        ] {
            assert_eq!(any(text), zoned, "{text}");
        }
        // a day alone is one of UTC when it is written the ISO way
        assert_eq!(any("2024-03-03"), utc(&[2024, 3, 3]));
        assert_eq!(any("March 3, 2024"), local(&[2024, 3, 3]));
        for text in [
            "",
            "3 février 2024",
            "2024-13-03",
            "2024-03-03T25:00",
            "soon",
            "13/13/2024",
        ] {
            assert_eq!(any(text), None, "{text}");
        }
    }
}
