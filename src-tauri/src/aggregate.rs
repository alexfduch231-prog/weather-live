//! Consensus aggregation of forecasts from multiple sources.
use crate::cities::City;
use crate::sources::{self, CurrentFc, SourceResult, SOURCE_ORDER};
use chrono::{Datelike, Duration, SecondsFormat, TimeZone, Timelike};
use serde::Serialize;
use serde_json::{json, Value};
use std::cmp::Reverse;
use std::collections::BTreeMap;

const WD_RU: [&str; 7] = ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"];
const WD_FULL: [&str; 7] = ["Понедельник", "Вторник", "Среда", "Четверг", "Пятница", "Суббота", "Воскресенье"];
const MONTH_RU: [&str; 12] = [
    "января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября",
    "ноября", "декабря",
];

fn cat_label(cat: &str) -> &'static str {
    match cat {
        "clear" => "Ясно",
        "partly" => "Малооблачно",
        "overcast" => "Облачно",
        "snow" => "Снег",
        "sleet" => "Мокрый снег",
        "rain" => "Дождь",
        "fog" => "Туман",
        "thunder" => "Гроза",
        _ => "—",
    }
}

#[derive(Serialize, Clone)]
struct DayRow {
    id: String,
    name: String,
    tmin: Option<f64>,
    tmax: Option<f64>,
    desc: Option<String>,
    cat: Option<String>,
    wind: Option<f64>,
    wind_dir: Option<String>,
    precip_prob: Option<f64>,
    stale: bool,
}

#[derive(Clone)]
struct HourRow {
    temp: Option<f64>,
    feels: Option<f64>,
    cat: Option<String>,
    prob: Option<f64>,
    wind: Option<f64>,
    wind_dir: Option<String>,
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn median(vals: &[f64]) -> Option<f64> {
    if vals.is_empty() {
        return None;
    }
    let mut v = vals.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = v.len();
    if n % 2 == 1 {
        Some(v[n / 2])
    } else {
        Some((v[n / 2 - 1] + v[n / 2]) / 2.0)
    }
}

fn pstdev(vals: &[f64]) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    let m = vals.iter().sum::<f64>() / vals.len() as f64;
    let var = vals.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / vals.len() as f64;
    var.sqrt()
}

fn trimmed_mean(vals: &[f64], tol_min: f64) -> (Option<f64>, usize) {
    let vals: Vec<f64> = vals.iter().cloned().filter(|v| v.is_finite()).collect();
    if vals.is_empty() {
        return (None, 0);
    }
    if vals.len() <= 2 {
        return (Some(vals.iter().sum::<f64>() / vals.len() as f64), vals.len());
    }
    let med = median(&vals).unwrap_or(0.0);
    let devs: Vec<f64> = vals.iter().map(|v| (v - med).abs()).collect();
    let mad = median(&devs).unwrap_or(0.0);
    let tol = tol_min.max(2.5 * 1.4826 * mad);
    let mut kept: Vec<f64> = vals.iter().cloned().filter(|v| (v - med).abs() <= tol).collect();
    if kept.is_empty() {
        kept = vec![med];
    }
    (Some(kept.iter().sum::<f64>() / kept.len() as f64), kept.len())
}

fn wind_chill(t: Option<f64>, v: Option<f64>) -> Option<f64> {
    let (t, v) = (t?, v?);
    if t > 10.0 || v < 1.3 {
        return Some(t);
    }
    let p = v.powf(0.16);
    Some((13.12 + 0.6215 * t - 11.37 * p + 0.3965 * t * p).round())
}

fn mode(vals: &[String]) -> Option<String> {
    let mut counts: Vec<(String, usize)> = vec![];
    for v in vals {
        if let Some(e) = counts.iter_mut().find(|(k, _)| k == v) {
            e.1 += 1;
        } else {
            counts.push((v.clone(), 1));
        }
    }
    counts.sort_by_key(|(_, c)| Reverse(*c));
    counts.first().map(|(k, _)| k.clone())
}

fn consensus_cat(votes: &[String]) -> Option<String> {
    const ORDER: [&str; 8] = ["thunder", "snow", "sleet", "rain", "fog", "overcast", "partly", "clear"];
    let votes: Vec<String> = votes.iter().filter(|v| !v.is_empty()).cloned().collect();
    if votes.is_empty() {
        return None;
    }
    let mut counts: Vec<(String, usize)> = vec![];
    for v in &votes {
        if let Some(e) = counts.iter_mut().find(|(k, _)| k == v) {
            e.1 += 1;
        } else {
            counts.push((v.clone(), 1));
        }
    }
    counts.sort_by_key(|(k, c)| (Reverse(*c), ORDER.iter().position(|o| o == k).unwrap_or(99)));
    counts.first().map(|(k, _)| k.clone())
}

fn dir_ru(d: &str) -> Option<String> {
    let s = d.to_uppercase().trim().replace('°', "");
    let mapped: Option<&str> = match s.as_str() {
        "N" | "NNE" | "С" => Some("С"),
        "NE" | "ENE" | "СВ" => Some("СВ"),
        "E" | "ESE" | "В" => Some("В"),
        "SE" | "SSE" | "ЮВ" => Some("ЮВ"),
        "S" | "SSW" | "Ю" => Some("Ю"),
        "SW" | "WSW" | "ЮЗ" => Some("ЮЗ"),
        "W" | "WNW" | "З" => Some("З"),
        "NW" | "NNW" | "СЗ" => Some("СЗ"),
        _ => None,
    };
    if let Some(m) = mapped {
        return Some(m.to_string());
    }
    if s.chars().any(|c| "СВЮЗ".contains(c)) {
        Some(s.chars().take(2).collect())
    } else {
        None
    }
}

pub fn aggregate(merged: &BTreeMap<String, SourceResult>, days_ahead: i64, city: &City) -> Value {
    let ctz = city.tz_fixed();
    let generated = chrono::Utc::now().with_timezone(&ctz);
    let today = generated.date_naive();
    let mut day_sources: BTreeMap<String, Vec<DayRow>> = BTreeMap::new();
    for (sid, r) in merged {
        if !r.ok {
            continue;
        }
        let name = r.name_or_id();
        for (date, d) in &r.days {
            day_sources.entry(date.clone()).or_default().push(DayRow {
                id: sid.clone(),
                name: name.clone(),
                tmin: d.tmin,
                tmax: d.tmax,
                desc: d.desc.clone(),
                cat: d.cat.clone(),
                wind: d.wind,
                wind_dir: d.wind_dir.clone(),
                precip_prob: d.precip_prob,
                stale: r.stale,
            });
        }
    }

    let mut days: Vec<Value> = vec![];
    for i in 0..days_ahead {
        let d = today + Duration::days(i);
        let iso = d.format("%Y-%m-%d").to_string();
        let rows: Vec<DayRow> = day_sources.get(&iso).cloned().unwrap_or_default();
        let mins: Vec<f64> = rows.iter().filter_map(|x| x.tmin).collect();
        let maxs: Vec<f64> = rows.iter().filter_map(|x| x.tmax).collect();
        let (mut cmin, _) = trimmed_mean(&mins, 2.5);
        let (mut cmax, _) = trimmed_mean(&maxs, 2.5);
        if let (Some(a), Some(b)) = (cmin, cmax) {
            if a > b {
                cmin = Some(b);
                cmax = Some(a);
            }
        }
        let cats: Vec<String> = rows.iter().filter_map(|x| x.cat.clone()).collect();
        let cat = consensus_cat(&cats);
        let winds: Vec<f64> = rows.iter().filter_map(|x| x.wind).collect();
        let wdirs: Vec<String> = rows
            .iter()
            .filter_map(|x| x.wind_dir.as_deref())
            .filter_map(dir_ru)
            .collect();
        let wdir = mode(&wdirs);
        let probs: Vec<f64> = rows.iter().filter_map(|x| x.precip_prob).collect();
        let wind_avg = median(&winds).map(round1);
        let mut agree = 0i64;
        if !mins.is_empty() && !maxs.is_empty() {
            if let (Some(cmn), Some(cmx)) = (cmin, cmax) {
                let close = rows
                    .iter()
                    .filter(|x| match (x.tmin, x.tmax) {
                        (Some(a), Some(b)) => (a - cmn).abs() <= 2.5 && (b - cmx).abs() <= 2.5,
                        _ => false,
                    })
                    .count();
                if !rows.is_empty() {
                    agree = (100.0 * close as f64 / rows.len() as f64).round() as i64;
                }
            }
        }
        let spread = if mins.len() > 1 { round1(pstdev(&mins)) } else { 0.0 };
        let mut rows_sorted = rows.clone();
        rows_sorted.sort_by(|a, b| b.name.chars().count().cmp(&a.name.chars().count()));
        let desc = cat.as_deref().map(cat_label).unwrap_or("—");
        days.push(json!({
            "date": iso,
            "weekday": WD_RU[d.weekday().num_days_from_monday() as usize],
            "weekday_full": WD_FULL[d.weekday().num_days_from_monday() as usize],
            "day": d.day(),
            "month": MONTH_RU[(d.month() - 1) as usize],
            "is_today": i == 0,
            "is_tomorrow": i == 1,
            "tmin": cmin.map(|v| v.round() as i64),
            "tmax": cmax.map(|v| v.round() as i64),
            "tmin_exact": cmin.map(round1),
            "tmax_exact": cmax.map(round1),
            "cat": cat,
            "desc": desc,
            "wind": wind_avg,
            "wind_dir": wdir,
            "precip_prob": median(&probs).map(|v| v.round() as i64),
            "confidence": agree,
            "spread": spread,
            "n_sources": rows.len(),
            "feels_min": wind_chill(cmin, wind_avg),
            "feels_max": wind_chill(cmax, wind_avg),
            "sources": rows_sorted,
        }));
    }

    // ---- current conditions
    let mut cur_candidates: Vec<(String, String, &CurrentFc)> = vec![];
    for (sid, r) in merged {
        if let Some(c) = &r.current {
            if c.temp.is_some() {
                cur_candidates.push((sid.clone(), r.name_or_id(), c));
            }
        }
    }
    cur_candidates.sort_by_key(|(sid, _, _)| if sid == "gismeteo" { 0 } else if sid == "wttr" { 1 } else { 2 });
    let temps: Vec<f64> = cur_candidates.iter().filter_map(|(_, _, c)| c.temp).collect();
    let cur_temp = median(&temps).map(|v| v.round() as i64);
    let mut cur_feels: Option<f64> = None;
    let mut cur_desc: Option<String> = None;
    let mut cur_cat: Option<String> = None;
    let mut cur_wind: Option<f64> = None;
    let mut cur_dir: Option<String> = None;
    let mut cur_hum: Option<i64> = None;
    let mut cur_press: Option<i64> = None;
    let mut cur_obs: Option<String> = None;
    let mut cur_source: Option<String> = None;
    for (_, name, c) in &cur_candidates {
        if cur_desc.is_none() {
            if let Some(d) = c.desc.as_ref().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
                cur_cat = sources::cat_from_text(&d).map(str::to_string);
                cur_desc = Some(d);
                cur_source = Some(name.clone());
            }
        }
        if cur_feels.is_none() {
            cur_feels = c.feels;
        }
        if cur_wind.is_none() {
            cur_wind = c.wind.map(round1);
        }
        if cur_dir.is_none() {
            cur_dir = c.wind_dir.as_deref().filter(|s| !s.is_empty()).and_then(dir_ru);
        }
        if cur_hum.is_none() {
            cur_hum = c.humidity.map(|v| v.round() as i64);
        }
        if cur_press.is_none() {
            cur_press = c.pressure.map(|v| v.round() as i64);
        }
        if cur_obs.is_none() {
            cur_obs = c
                .observed
                .as_ref()
                .map(|s| s.chars().skip(11).take(5).collect::<String>())
                .filter(|s| !s.is_empty());
        }
    }
    if cur_wind.is_none() && cur_candidates.iter().any(|(_, _, c)| c.wind.is_some()) {
        let ws: Vec<f64> = cur_candidates.iter().filter_map(|(_, _, c)| c.wind).collect();
        cur_wind = median(&ws).map(round1);
    }
    if cur_feels.is_none() {
        cur_feels = wind_chill(cur_temp.map(|t| t as f64), cur_wind);
    }
    let current = json!({
        "temp": cur_temp,
        "feels": cur_feels,
        "desc": cur_desc.unwrap_or_else(|| "—".to_string()),
        "cat": cur_cat,
        "wind": cur_wind,
        "wind_dir": cur_dir,
        "humidity": cur_hum,
        "pressure": cur_press,
        "observed": cur_obs,
        "source": cur_source,
        "samples": cur_candidates.len(),
    });

    // ---- hourly consensus
    let mut hour_sources: BTreeMap<String, Vec<HourRow>> = BTreeMap::new();
    for (sid, r) in merged {
        if !r.ok {
            continue;
        }
        for (key, h) in &r.hourly {
            hour_sources.entry(key.clone()).or_default().push(HourRow {
                temp: h.temp,
                feels: h.feels,
                cat: h.cat.clone(),
                prob: h.prob,
                wind: h.wind,
                wind_dir: h.wind_dir.clone(),
            });
        }
    }
    let mut hourly: Vec<Value> = vec![];
    let start = generated
        .with_minute(0)
        .and_then(|x| x.with_second(0))
        .and_then(|x| x.with_nanosecond(0))
        .unwrap_or(generated);
    let end_date = today + Duration::days(days_ahead - 1);
    let horizon_end = city.tz_fixed()
        .with_ymd_and_hms(end_date.year(), end_date.month(), end_date.day(), 23, 0, 0)
        .single()
        .unwrap_or(start);
    let mut k: i64 = 0;
    loop {
        let t = start + Duration::hours(k);
        k += 1;
        if t > horizon_end {
            break;
        }
        let key = t.format("%Y-%m-%dT%H:00").to_string();
        let rows: Vec<HourRow> = hour_sources.get(&key).cloned().unwrap_or_default();
        let temps: Vec<f64> = rows.iter().filter_map(|x| x.temp).collect();
        if temps.is_empty() {
            continue;
        }
        let (ctemp_opt, n) = trimmed_mean(&temps, 2.0);
        let ctemp = match ctemp_opt {
            Some(v) => v,
            None => continue,
        };
        let winds: Vec<f64> = rows.iter().filter_map(|x| x.wind).collect();
        let cwind = median(&winds).map(round1);
        let feels_vals: Vec<f64> = rows.iter().filter_map(|x| x.feels).collect();
        let cfeels: Option<i64> = if !feels_vals.is_empty() {
            median(&feels_vals).map(|v| v.round() as i64)
        } else {
            wind_chill(Some(round1(ctemp)), cwind).map(|v| v as i64)
        };
        let cats: Vec<String> = rows.iter().filter_map(|x| x.cat.clone()).collect();
        let cat = consensus_cat(&cats);
        let wdirs: Vec<String> = rows
            .iter()
            .filter_map(|x| x.wind_dir.as_deref())
            .filter_map(dir_ru)
            .collect();
        let wdir = mode(&wdirs);
        let probs: Vec<f64> = rows.iter().filter_map(|x| x.prob).collect();
        let d = t.date_naive();
        let desc = cat.as_deref().map(cat_label).unwrap_or("—");
        hourly.push(json!({
            "key": key,
            "ts": t.timestamp(),
            "time": t.format("%H:%M").to_string(),
            "hour": t.hour(),
            "date": d.format("%Y-%m-%d").to_string(),
            "day": d.day(),
            "month": MONTH_RU[(d.month() - 1) as usize],
            "weekday": WD_RU[d.weekday().num_days_from_monday() as usize],
            "is_today": d == today,
            "is_tomorrow": d == today + Duration::days(1),
            "day_index": (d - today).num_days(),
            "temp": round1(ctemp),
            "temp_int": ctemp.round() as i64,
            "feels": cfeels,
            "cat": cat,
            "desc": desc,
            "wind": cwind,
            "wind_dir": wdir,
            "precip_prob": median(&probs).map(|v| v.round() as i64),
            "n": n,
            "spread": if temps.len() > 1 { round1(pstdev(&temps)) } else { 0.0 },
        }));
    }

    // ---- source status
    let mk_status = |r: &SourceResult| -> Value {
        json!({
            "id": r.id,
            "name": r.name_or_id(),
            "ok": r.ok,
            "stale": r.stale,
            "days": r.days.len(),
            "error": r.error,
            "updated": r.updated,
        })
    };
    let mut src_status: Vec<Value> = vec![];
    let mut seen: Vec<String> = vec![];
    for want in SOURCE_ORDER {
        if let Some(r) = merged.get(want) {
            src_status.push(mk_status(r));
            seen.push(want.to_string());
        }
    }
    for (sid, r) in merged {
        if !seen.contains(sid) {
            src_status.push(mk_status(r));
        }
    }
    let ok_count = src_status
        .iter()
        .filter(|s| s.get("ok").and_then(|v| v.as_bool()).unwrap_or(false))
        .count();
    let total = src_status.len();

    json!({
        "city_id": city.id,
        "city": city.name,
        "region": city.region_full(),
        "lat": city.lat,
        "lon": city.lon,
        "tz_offset": city.tz,
        "timezone": city.tz_label(),
        "generated_at": generated.to_rfc3339_opts(SecondsFormat::Secs, false),
        "generated_ts": generated.timestamp(),
        "current": current,
        "days": days,
        "hourly": hourly,
        "sources": src_status,
        "sources_ok": ok_count,
        "sources_total": total,
    })
}
