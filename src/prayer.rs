//! Prayer times, computed locally with the Egyptian General Authority of Survey method
//! (Fajr 19.5 degrees, Isha 17.5 degrees).

use chrono::{Datelike, Local, NaiveDate, NaiveDateTime, Offset, TimeZone, Timelike};

pub const NAMES: [&str; 6] = ["Fajr", "Sunrise", "Dhuhr", "Asr", "Maghrib", "Isha"];

pub const CITIES: &[(&str, f64, f64)] = &[
    ("Cairo", 30.0444, 31.2357),
    ("Giza", 30.0131, 31.2089),
    ("Alexandria", 31.2001, 29.9187),
    ("Port Said", 31.2653, 32.3019),
    ("Suez", 29.9668, 32.5498),
    ("Ismailia", 30.5965, 32.2715),
    ("Damietta", 31.4175, 31.8144),
    ("Mansoura", 31.0409, 31.3785),
    ("Zagazig", 30.5877, 31.5020),
    ("Banha", 30.4669, 31.1848),
    ("Kafr El Sheikh", 31.1107, 30.9388),
    ("Tanta", 30.7865, 31.0004),
    ("Shibin El Kom", 30.5503, 31.0106),
    ("Damanhur", 31.0341, 30.4682),
    ("Fayoum", 29.3084, 30.8428),
    ("Beni Suef", 29.0661, 31.0994),
    ("Minya", 28.1099, 30.7503),
    ("Assiut", 27.1783, 31.1859),
    ("Sohag", 26.5591, 31.6957),
    ("Qena", 26.1551, 32.7160),
    ("Luxor", 25.6872, 32.6396),
    ("Aswan", 24.0889, 32.8998),
    ("Hurghada", 27.2579, 33.8116),
    ("Sharm El Sheikh", 27.9158, 34.3300),
    ("Arish", 31.1316, 33.7984),
    ("Marsa Matrouh", 31.3543, 27.2373),
    ("Kharga", 25.4514, 30.5468),
];

fn sind(d: f64) -> f64 { d.to_radians().sin() }
fn cosd(d: f64) -> f64 { d.to_radians().cos() }

/// Returns (declination in degrees, equation of time in hours).
fn sun(jd: f64) -> (f64, f64) {
    let d = jd - 2451545.0;
    let g = (357.529 + 0.98560028 * d).rem_euclid(360.0);
    let q = (280.459 + 0.98564736 * d).rem_euclid(360.0);
    let l = (q + 1.915 * sind(g) + 0.020 * sind(2.0 * g)).rem_euclid(360.0);
    let e = 23.439 - 0.00000036 * d;
    let ra = (cosd(e) * sind(l)).atan2(cosd(l)).to_degrees() / 15.0;
    let mut eqt = q / 15.0 - ra.rem_euclid(24.0);
    if eqt > 12.0 { eqt -= 24.0 }
    if eqt < -12.0 { eqt += 24.0 }
    ((sind(e) * sind(l)).asin().to_degrees(), eqt)
}

/// Hours (local clock) for the six times, without user offsets.
pub fn hours(date: NaiveDate, lat: f64, lon: f64, tz: f64, asr_factor: f64) -> [f64; 6] {
    let jd = date.num_days_from_ce() as f64 + 1_721_424.5 - lon / 360.0;
    let noon = |t: f64| (12.0 - sun(jd + t).1).rem_euclid(24.0);
    let at = |angle: f64, t: f64, before: bool| {
        let decl = sun(jd + t).0;
        let x = (-sind(angle) - sind(decl) * sind(lat)) / (cosd(decl) * cosd(lat));
        let h = x.clamp(-1.0, 1.0).acos().to_degrees() / 15.0;
        noon(t) + if before { -h } else { h }
    };
    let asr = {
        let decl = sun(jd + 13.0 / 24.0).0;
        let angle = -(1.0 / (asr_factor + (lat - decl).abs().to_radians().tan())).atan().to_degrees();
        at(angle, 13.0 / 24.0, false)
    };
    let shift = tz - lon / 15.0;
    [
        at(19.5, 5.0 / 24.0, true),
        at(0.833, 6.0 / 24.0, true),
        noon(0.5),
        asr,
        at(0.833, 18.0 / 24.0, false),
        at(17.5, 18.0 / 24.0, false),
    ]
    .map(|h| h + shift)
}

pub fn times(date: NaiveDate, cfg: &crate::config::Prayer) -> [NaiveDateTime; 6] {
    let city = CITIES.iter().find(|c| c.0 == cfg.city).unwrap_or(&CITIES[0]);
    let lat = cfg.custom_lat.trim().parse().unwrap_or(city.1);
    let lon = cfg.custom_lon.trim().parse().unwrap_or(city.2);
    // Windows' time zone, so Egypt's summer time is followed automatically.
    let tz = date
        .and_hms_opt(12, 0, 0)
        .and_then(|n| Local.from_local_datetime(&n).earliest())
        .map(|d| d.offset().fix().local_minus_utc() as f64 / 3600.0)
        .unwrap_or(2.0);
    let offsets = [cfg.fajr_offset, cfg.sunrise_offset, cfg.dhuhr_offset, cfg.asr_offset, cfg.maghrib_offset, cfg.isha_offset];
    let h = hours(date, lat, lon, tz, if cfg.hanafi_asr { 2.0 } else { 1.0 });
    let midnight = date.and_hms_opt(0, 0, 0).unwrap();
    std::array::from_fn(|i| midnight + chrono::Duration::minutes((h[i] * 60.0).round() as i64 + offsets[i] as i64))
}

/// The next prayer after `now` (sunrise is not a prayer), as (index, time).
pub fn next(now: NaiveDateTime, cfg: &crate::config::Prayer) -> (usize, NaiveDateTime) {
    for day in 0..2 {
        let t = times(now.date() + chrono::Duration::days(day), cfg);
        if let Some(i) = (0..6).find(|&i| i != 1 && t[i] > now) {
            return (i, t[i]);
        }
    }
    (0, now)
}

pub fn clock(t: NaiveDateTime, h24: bool) -> String {
    if h24 {
        format!("{:02}:{:02}", t.hour(), t.minute())
    } else {
        t.format("%-I:%M %p").to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cairo_new_year() {
        let got = hours(NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(), 30.0444, 31.2357, 2.0, 1.0);
        // Published Egyptian times for Cairo, within a few minutes.
        let want = [5.0 + 19.0 / 60.0, 6.0 + 51.0 / 60.0, 11.0 + 59.0 / 60.0, 14.0 + 47.0 / 60.0, 17.0 + 7.0 / 60.0, 18.0 + 29.0 / 60.0];
        for i in 0..6 {
            assert!((got[i] - want[i]).abs() < 4.0 / 60.0, "{}: {} vs {}", NAMES[i], got[i], want[i]);
        }
    }
}
