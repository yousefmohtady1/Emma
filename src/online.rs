//! Small pieces that do not touch Windows: calendar feed, lyrics, weather, currency, sums, moon.

use chrono::{Datelike, Duration, Months, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde_json::Value;

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(15))
        .user_agent("Emma/0.1")
        .build()
}

// ---------- Google Calendar (secret iCal address) ----------

#[derive(Clone)]
pub struct Event {
    pub start: NaiveDateTime,
    pub title: String,
    pub all_day: bool,
}

pub fn fetch_calendar(url: &str, today: NaiveDate) -> Result<Vec<Event>, String> {
    let text = agent().get(url).call().map_err(|_| "Could not read the calendar link.")?.into_string().map_err(|e| e.to_string())?;
    Ok(parse_ical(&text, today - Duration::days(40), today + Duration::days(120)))
}

fn parse_time(value: &str) -> Option<(NaiveDateTime, bool)> {
    if value.len() == 8 {
        return Some((NaiveDate::parse_from_str(value, "%Y%m%d").ok()?.and_hms_opt(0, 0, 0)?, true));
    }
    let utc = value.ends_with('Z');
    let t = NaiveDateTime::parse_from_str(value.trim_end_matches('Z'), "%Y%m%dT%H%M%S").ok()?;
    // Times with a TZID are taken as local wall-clock time.
    let t = if utc { Utc.from_utc_datetime(&t).with_timezone(&chrono::Local).naive_local() } else { t };
    Some((t, false))
}

pub fn parse_ical(text: &str, from: NaiveDate, to: NaiveDate) -> Vec<Event> {
    let unfolded = text.replace("\r\n", "\n").replace("\n ", "").replace("\n\t", "");
    let mut out = Vec::new();
    let mut excluded = Vec::new();
    let (mut start, mut title, mut rule) = (None, String::new(), String::new());
    for line in unfolded.lines() {
        let (name, value) = line.split_once(':').unwrap_or((line, ""));
        match name.split(';').next().unwrap_or("") {
            "BEGIN" if value == "VEVENT" => {
                start = None;
                title.clear();
                rule.clear();
                excluded.clear();
            }
            "DTSTART" => start = parse_time(value),
            "SUMMARY" => title = value.replace("\\,", ",").replace("\\;", ";").replace("\\n", " "),
            "RRULE" => rule = value.to_string(),
            "EXDATE" => excluded.extend(value.split(',').filter_map(parse_time).map(|t| t.0.date())),
            "END" if value == "VEVENT" => {
                if let Some((first, all_day)) = start {
                    for day in occurrences(first.date(), &rule, from, to) {
                        if !excluded.contains(&day) {
                            out.push(Event { start: day.and_time(first.time()), title: title.clone(), all_day });
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out.sort_by_key(|e| e.start);
    out
}

/// Days on which an event falls inside [from, to]. Handles FREQ, INTERVAL, COUNT, UNTIL, BYDAY.
fn occurrences(first: NaiveDate, rule: &str, from: NaiveDate, to: NaiveDate) -> Vec<NaiveDate> {
    let part = |k: &str| rule.split(';').find_map(|p| p.strip_prefix(k)?.strip_prefix('='));
    let Some(freq) = part("FREQ") else {
        return if first >= from && first <= to { vec![first] } else { vec![] };
    };
    let interval: u32 = part("INTERVAL").and_then(|v| v.parse().ok()).unwrap_or(1).max(1);
    let mut left: u32 = part("COUNT").and_then(|v| v.parse().ok()).unwrap_or(u32::MAX);
    let until = part("UNTIL").and_then(|v| NaiveDate::parse_from_str(v.get(..8)?, "%Y%m%d").ok());
    let end = until.map_or(to, |u| u.min(to));
    let byday: Vec<u32> = part("BYDAY")
        .map(|v| v.split(',').filter_map(|d| ["MO", "TU", "WE", "TH", "FR", "SA", "SU"].iter().position(|x| d.ends_with(x)).map(|i| i as u32)).collect())
        .unwrap_or_default();

    let mut out = Vec::new();
    for step in 0..6000u32 {
        let n = step * interval;
        let days: Vec<NaiveDate> = match freq {
            "DAILY" => vec![first + Duration::days(n as i64)],
            "WEEKLY" if !byday.is_empty() => {
                let monday = first - Duration::days(first.weekday().num_days_from_monday() as i64) + Duration::weeks(n as i64);
                let mut v: Vec<_> = byday.iter().map(|&d| monday + Duration::days(d as i64)).filter(|d| *d >= first).collect();
                v.sort();
                v
            }
            "WEEKLY" => vec![first + Duration::weeks(n as i64)],
            "MONTHLY" => first.checked_add_months(Months::new(n)).into_iter().collect(),
            "YEARLY" => first.checked_add_months(Months::new(n * 12)).into_iter().collect(),
            _ => vec![first],
        };
        for d in days {
            if d > end || left == 0 {
                return out;
            }
            left -= 1;
            if d >= from {
                out.push(d);
            }
        }
    }
    out
}

// ---------- Synced lyrics (LRCLIB) ----------

pub fn parse_lrc(text: &str) -> Vec<(f64, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let Some((stamp, words)) = line.strip_prefix('[').and_then(|l| l.split_once(']')) else { continue };
        let Some((m, s)) = stamp.split_once(':') else { continue };
        if let (Ok(m), Ok(s)) = (m.parse::<f64>(), s.parse::<f64>()) {
            out.push((m * 60.0 + s, words.trim().to_string()));
        }
    }
    out
}

pub fn fetch_lyrics(track: &str, artist: &str) -> Vec<(f64, String)> {
    let found = agent()
        .get("https://lrclib.net/api/search")
        .query("track_name", track)
        .query("artist_name", artist)
        .call()
        .ok()
        .and_then(|r| r.into_json::<Value>().ok());
    found
        .as_ref()
        .and_then(|v| v.as_array())
        .and_then(|a| a.iter().find_map(|x| x["syncedLyrics"].as_str()))
        .map(parse_lrc)
        .unwrap_or_default()
}

// ---------- Weather (Open-Meteo) ----------

pub fn fetch_weather(lat: f64, lon: f64) -> Option<(String, String)> {
    let url = format!("https://api.open-meteo.com/v1/forecast?latitude={lat:.2}&longitude={lon:.2}&current=temperature_2m,weather_code");
    let v: Value = agent().get(&url).call().ok()?.into_json().ok()?;
    let temp = v.pointer("/current/temperature_2m")?.as_f64()?;
    let sky = match v.pointer("/current/weather_code")?.as_i64()? {
        0 => "Clear",
        1..=3 => "Cloudy",
        45 | 48 => "Fog",
        51..=67 | 80..=82 => "Rain",
        71..=77 | 85 | 86 => "Snow",
        _ => "Storm",
    };
    Some((format!("{temp:.0}\u{00B0}C"), sky.to_string()))
}

// ---------- Quick sums and currency ----------

/// Evaluates + - * / and parentheses.
pub fn sum(expr: &str) -> Option<f64> {
    let chars: Vec<char> = expr.chars().filter(|c| !c.is_whitespace() && *c != ',').collect();
    let mut i = 0;
    let v = add(&chars, &mut i, 0)?;
    (i == chars.len() && v.is_finite()).then_some(v)
}

fn add(c: &[char], i: &mut usize, depth: u8) -> Option<f64> {
    let mut v = mul(c, i, depth)?;
    while let Some(&op @ ('+' | '-')) = c.get(*i) {
        *i += 1;
        let r = mul(c, i, depth)?;
        if op == '+' { v += r } else { v -= r }
    }
    Some(v)
}

fn mul(c: &[char], i: &mut usize, depth: u8) -> Option<f64> {
    let mut v = atom(c, i, depth)?;
    while let Some(&op @ ('*' | '/' | 'x')) = c.get(*i) {
        *i += 1;
        let r = atom(c, i, depth)?;
        if op == '/' { v /= r } else { v *= r }
    }
    Some(v)
}

fn atom(c: &[char], i: &mut usize, depth: u8) -> Option<f64> {
    if depth > 40 {
        return None;
    }
    match c.get(*i)? {
        '-' => {
            *i += 1;
            Some(-atom(c, i, depth + 1)?)
        }
        '(' => {
            *i += 1;
            let v = add(c, i, depth + 1)?;
            (c.get(*i) == Some(&')')).then(|| *i += 1)?;
            Some(v)
        }
        _ => {
            let start = *i;
            while c.get(*i).is_some_and(|x| x.is_ascii_digit() || *x == '.') {
                *i += 1;
            }
            c[start..*i].iter().collect::<String>().parse().ok()
        }
    }
}

/// "100 usd to egp" -> (100, "USD", "EGP")
pub fn currency_query(q: &str) -> Option<(f64, String, String)> {
    let words: Vec<&str> = q.trim().trim_end_matches('=').split_whitespace().collect();
    let joined = words.join(" ").to_lowercase();
    let (left, to) = joined.split_once(" to ")?;
    let split = left.find(|c: char| c.is_alphabetic())?;
    let (amount, from) = left.split_at(split);
    let code = |s: &str| (s.len() == 3 && s.chars().all(|c| c.is_ascii_alphabetic())).then(|| s.to_uppercase());
    Some((sum(amount)?, code(from.trim())?, code(to.trim())?))
}

pub fn convert(amount: f64, from: &str, to: &str) -> Result<String, String> {
    let url = format!("https://open.er-api.com/v6/latest/{from}");
    let v: Value = agent().get(&url).call().map_err(|_| "Could not get exchange rates.")?.into_json().map_err(|e| e.to_string())?;
    let rate = v["rates"][to].as_f64().ok_or("Unknown currency code.")?;
    Ok(format!("{amount} {from} = {:.2} {to}", amount * rate))
}

// ---------- Moon ----------

pub fn moon(date: NaiveDate) -> (&'static str, u32) {
    let new_moon = NaiveDate::from_ymd_opt(2000, 1, 6).unwrap();
    let age = ((date - new_moon).num_days() as f64 - 0.26).rem_euclid(29.530588853);
    let lit = ((1.0 - (age / 29.530588853 * std::f64::consts::TAU).cos()) / 2.0 * 100.0).round() as u32;
    let names = ["New moon", "Waxing crescent", "First quarter", "Waxing gibbous", "Full moon", "Waning gibbous", "Last quarter", "Waning crescent"];
    (names[((age / 29.530588853 * 8.0).round() as usize) % 8], lit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn sums_and_currency() {
        assert_eq!(sum("2+3*(4-1)"), Some(11.0));
        assert_eq!(sum("hello"), None);
        assert_eq!(sum("1/0"), None);
        assert_eq!(currency_query("100 usd to egp ="), Some((100.0, "USD".into(), "EGP".into())));
        assert_eq!(currency_query("how to cook"), None);
    }

    #[test]
    fn weekly_events_with_count_and_exceptions() {
        let ics = "BEGIN:VEVENT\r\nDTSTART:20260105T090000\r\nRRULE:FREQ=WEEKLY;BYDAY=MO,WE;COUNT=4\r\nEXDATE:20260107T090000\r\nSUMMARY:Gym\r\nEND:VEVENT\r\n";
        let days: Vec<_> = parse_ical(ics, d(2026, 1, 1), d(2026, 3, 1)).iter().map(|e| e.start.date()).collect();
        assert_eq!(days, vec![d(2026, 1, 5), d(2026, 1, 12), d(2026, 1, 14)]);
    }

    #[test]
    fn lrc_lines() {
        assert_eq!(parse_lrc("[01:02.50] hi\n[ar:x]"), vec![(62.5, "hi".to_string())]);
    }
}
