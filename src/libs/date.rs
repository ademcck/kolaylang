//! `date`: the calendar. The time zone rules are inside the program, so it gives the same answers on every computer.
use crate::mir::Ty;
use crate::native::{Args, Get, Put, native};
use crate::runtime::die;
use jiff::civil::{self, DateTime};
use jiff::fmt::temporal::Pieces;
use jiff::tz::{Offset, TimeZone};
use jiff::{Span, Timestamp, ZonedDateTime};

type R<T> = Result<T, String>;

/// The `Date` struct of the library: year, month, day, hour, minute, second, nanosecond, zone, offset
struct Date(ZonedDateTime);
type Parts = ((i64, i64, i64, i64, i64, i64), (i64, String, i64));
impl Put for Date {
    fn ty() -> Ty { Parts::ty() }
    fn slots() -> usize { Parts::slots() }
    unsafe fn put(self, out: *mut u64) {
        let z = &self.0;
        let zone = z.time_zone().iana_name().map_or_else(|| offset_text(z.offset()), String::from);
        let n = z.subsec_nanosecond() as i64;
        unsafe { ((z.year() as i64, z.month() as i64, z.day() as i64, z.hour() as i64, z.minute() as i64, z.second() as i64), (n, zone, z.offset().seconds() as i64)).put(out) }
    }
}
impl Get for Date {
    fn ty() -> Ty { Parts::ty() }
    unsafe fn get(a: &mut Args) -> Self {
        let mut n = [0; 7];
        for x in &mut n { *x = unsafe { i64::get(a) }; }
        let (name, offset) = unsafe { (<&str>::get(a), i64::get(a)) };
        let made = (|| {
            let z = zone(name).ok()?;
            // The offset tells which one is meant when clocks are set back and an hour comes twice.
            let t = Offset::from_seconds(i32::try_from(offset).ok()?).ok()?.to_timestamp(civil(&n)?).ok()?;
            Some(Date(ZonedDateTime::new(t, z)))
        })();
        made.unwrap_or_else(|| die(&format!("program stopped: {}-{}-{} {}:{}:{} in zone {name:?} is not a date, make dates with date.new", n[0], n[1], n[2], n[3], n[4], n[5]), 0))
    }
}

fn civil(n: &[i64]) -> Option<DateTime> {
    let small = |i: usize| i8::try_from(n[i]).ok();
    DateTime::new(n[0].try_into().ok()?, small(1)?, small(2)?, small(3)?, small(4)?, small(5)?, n.get(6).map_or(Some(0), |n| i32::try_from(*n).ok())?).ok()
}
fn offset_text(o: Offset) -> String {
    let s = o.seconds();
    if s == 0 { return "UTC".into(); }
    format!("{}{:02}:{:02}", if s < 0 { '-' } else { '+' }, s.abs() / 3600, s.abs() / 60 % 60)
}
fn zone(name: &str) -> R<TimeZone> {
    if name.is_empty() { return Ok(TimeZone::system()); }
    if name == "UTC" || name == "Z" { return Ok(TimeZone::UTC); }
    if let Some((h, m)) = name.strip_prefix(['+', '-']).and_then(|r| r.split_once(':')) {
        if let (Ok(h), Ok(m)) = (h.parse::<i32>(), m.parse::<i32>()) {
            let s = (h * 3600 + m * 60) * if name.starts_with('-') { -1 } else { 1 };
            if let (Ok(o), 0..60) = (Offset::from_seconds(s), m) { return Ok(TimeZone::fixed(o)); }
        }
    }
    TimeZone::get(name).map_err(|_| format!("there is no time zone {name:?}, write it like \"Europe/Istanbul\" or \"+03:00\""))
}
fn sure<T>(r: R<T>) -> T { r.unwrap_or_else(|e| die(&format!("program stopped: {e}"), 0)) }
fn at(d: DateTime, z: TimeZone) -> R<Date> { d.to_zoned_datetime(z).map(Date).map_err(|_| format!("{d} is outside the dates that can be used")) }

fn parse(t: &str, pattern: &str, z: &str) -> R<Date> {
    let bad = || format!("\"{t}\" is not a date{}", if pattern.is_empty() { String::new() } else { format!(" in the form {pattern}") });
    let text = t.trim();
    // If the text tells its own zone and another one is asked for, the moment is shown on the clocks of that zone.
    let moved = |d: ZonedDateTime| Ok(Date(if z.is_empty() { d } else { d.with_time_zone(zone(z)?) }));
    if !pattern.is_empty() {
        let b = jiff::fmt::strtime::parse(pattern, text).map_err(|_| bad())?;
        if let Ok(d) = b.to_zoned_datetime() { return moved(d); }
        if let Some(t) = b.timestamp() { return moved(t.to_zoned_datetime(zone(z)?)); }
        let day = b.to_date().map_err(|_| bad())?;
        return at(day.to_datetime(b.to_time().unwrap_or(civil::Time::midnight())), zone(z)?);
    }
    if let Ok(d) = text.parse::<ZonedDateTime>() { return moved(d); }
    if let Ok(p) = Pieces::parse(text) {
        let d = p.date().to_datetime(p.time().unwrap_or(civil::Time::midnight()));
        return match p.to_numeric_offset() {
            Some(o) => moved(d.to_zoned_datetime(TimeZone::fixed(o)).map_err(|_| bad())?),
            None if text.ends_with(['Z', 'z']) => moved(d.to_zoned_datetime(TimeZone::UTC).map_err(|_| bad())?),
            None => at(d, zone(z)?),
        };
    }
    // The form in e-mails and http headers: Sat, 26 Dec 2026 19:30:00 +0300
    jiff::fmt::rfc2822::parse(text).map_err(|_| bad()).and_then(moved)
}

native! { table:
    fn date_now(z: &str) -> Date { Date(Timestamp::now().to_zoned_datetime(sure(zone(z)))) }
    fn date_new(n: &[i64], z: &str) -> R<Date> {
        let d = civil(n).ok_or_else(|| format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02} does not exist", n[0], n[1], n[2], n[3], n[4], n[5]))?;
        at(d, zone(z)?)
    }
    fn date_parse(t: &str, pattern: &str, z: &str) -> R<Date> { parse(t, pattern, z) }
    fn date_from_unix(s: f64, z: &str) -> Date {
        let whole = s.floor();
        let t = Timestamp::new(whole as i64, ((s - whole) * 1e9) as i32).unwrap_or_else(|_| die(&format!("program stopped: {s} seconds is outside the dates that can be used"), 0));
        Date(t.to_zoned_datetime(sure(zone(z))))
    }
    fn date_format(d: Date, pattern: &str) -> String {
        jiff::fmt::strtime::format(pattern, &d.0).unwrap_or_else(|e| die(&format!("program stopped: invalid date pattern {pattern:?}: {e}"), 0))
    }
    fn date_iso(d: Date) -> String {
        let o = d.0.offset();
        let part = format!("{}", d.0.datetime());
        if o.seconds() == 0 { format!("{part}Z") } else { format!("{part}{}", offset_text(o)) }
    }
    fn date_unix(d: Date) -> f64 { let t = d.0.timestamp(); t.as_second() as f64 + t.subsec_nanosecond() as f64 / 1e9 }
    fn date_add(d: Date, n: &[i64]) -> Date {
        let made = (|| {
            let s = Span::new().try_years(n[0]).ok()?.try_months(n[1]).ok()?.try_weeks(n[2]).ok()?.try_days(n[3]).ok()?.try_hours(n[4]).ok()?.try_minutes(n[5]).ok()?.try_seconds(n[6]);
            // Units with different signs cannot be in one span, so they are added one by one, the largest first.
            s.ok()?;
            let one = [Span::new().years(n[0]), Span::new().months(n[1]), Span::new().weeks(n[2]), Span::new().days(n[3]), Span::new().hours(n[4]), Span::new().minutes(n[5]), Span::new().seconds(n[6])];
            one.into_iter().try_fold(d.0.clone(), |d, s| d.checked_add(s).ok())
        })();
        Date(made.unwrap_or_else(|| die("program stopped: date.add: the result is outside the dates that can be used", 0)))
    }
    fn date_to_zone(d: Date, z: &str) -> R<Date> { Ok(Date(d.0.with_time_zone(zone(z)?))) }
    fn date_start_of(d: Date, unit: &str) -> Date {
        let z = d.0;
        let day = |d: civil::Date| d.to_datetime(civil::Time::midnight()).to_zoned_datetime(z.time_zone().clone());
        let made = match unit {
            "year" => day(z.date().first_of_year()),
            "month" => day(z.date().first_of_month()),
            "week" => day(z.date().checked_sub(Span::new().days(z.weekday().to_monday_zero_offset())).unwrap_or(z.date())),
            "day" => day(z.date()),
            "hour" => z.with().minute(0).second(0).subsec_nanosecond(0).build(),
            "minute" => z.with().second(0).subsec_nanosecond(0).build(),
            _ => die(&format!("program stopped: start_of({unit:?}): the unit must be \"year\", \"month\", \"week\", \"day\", \"hour\" or \"minute\""), 0),
        };
        Date(sure(made.map_err(|e| e.to_string())))
    }
    fn date_weekday(d: Date) -> i64 { d.0.weekday().to_monday_one_offset() as i64 }
    fn date_week(d: Date) -> i64 { d.0.date().iso_week_date().week() as i64 }
    fn date_day_of_year(d: Date) -> i64 { d.0.day_of_year() as i64 }
    fn date_days_in_month(d: Date) -> i64 { d.0.days_in_month() as i64 }
    fn date_compare(a: Date, b: Date) -> i64 { a.0.timestamp().cmp(&b.0.timestamp()) as i64 }
    fn date_seconds_until(a: Date, b: Date) -> f64 { a.0.duration_until(&b.0).as_secs_f64() }
    fn date_days_until(a: Date, b: Date) -> i64 { a.0.date().duration_until(b.0.date()).as_hours() / 24 }
    fn date_duration(s: f64) -> String {
        if !s.is_finite() { return format!("{s}"); }
        let sign = if s < 0.0 { "-" } else { "" };
        let s = s.abs();
        if s < 1.0 { return if s == 0.0 { "0s".into() } else { format!("{sign}{:.0}ms", (s * 1000.0).max(1.0)) }; }
        let n = s.round() as u64;
        let parts = [(n / 86400, "d"), (n / 3600 % 24, "h"), (n / 60 % 60, "m"), (n % 60, "s")];
        format!("{sign}{}", parts.iter().filter(|p| p.0 > 0).map(|p| format!("{}{}", p.0, p.1)).collect::<Vec<_>>().join(" "))
    }
}
