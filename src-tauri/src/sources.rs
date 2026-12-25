//! Fetch and parse forecasts for a chosen Russian city from several weather sites.
//! Sarapul gets the extended nine-source set; any other city uses the five lat/lon sources.
use crate::cities::{self, City};
use chrono::{DateTime, Datelike, Duration, FixedOffset, NaiveDate, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Duration as StdDuration;

pub const LAT: f64 = 56.4773;
pub const LON: f64 = 53.7978;
pub const TZ_OFFSET_SEC: i32 = 4 * 3600;
pub const SOURCE_ORDER: [&str; 9] = [
    "gismeteo", "rp5", "worldweather", "mailru", "wttr", "metno", "om_icon", "om_ecmwf", "om_gfs",
];
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

pub fn tz() -> FixedOffset {
    FixedOffset::east_opt(TZ_OFFSET_SEC).expect("UTC+4")
}
pub fn now_local() -> DateTime<FixedOffset> {
    Utc::now().with_timezone(&tz())
}
pub fn today_local() -> NaiveDate {
    now_local().date_naive()
}
pub fn now_ts() -> i64 {
    Utc::now().timestamp()
}

// ------------------------------------------------------------------ data model
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct DayFc {
    #[serde(default)] pub tmin: Option<f64>,
    #[serde(default)] pub tmax: Option<f64>,
    #[serde(default)] pub desc: Option<String>,
    #[serde(default)] pub cat: Option<String>,
    #[serde(default)] pub wind: Option<f64>,
    #[serde(default)] pub wind_dir: Option<String>,
    #[serde(default)] pub precip: Option<f64>,
    #[serde(default)] pub precip_prob: Option<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct HourFc {
    #[serde(default)] pub temp: Option<f64>,
    #[serde(default)] pub feels: Option<f64>,
    #[serde(default)] pub prob: Option<f64>,
    #[serde(default)] pub wind: Option<f64>,
    #[serde(default)] pub wind_dir: Option<String>,
    #[serde(default)] pub cat: Option<String>,
    #[serde(default)] pub desc: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct CurrentFc {
    #[serde(default)] pub temp: Option<f64>,
    #[serde(default)] pub feels: Option<f64>,
    #[serde(default)] pub desc: Option<String>,
    #[serde(default)] pub wind: Option<f64>,
    #[serde(default)] pub wind_dir: Option<String>,
    #[serde(default)] pub humidity: Option<f64>,
    #[serde(default)] pub pressure: Option<f64>,
    #[serde(default)] pub observed: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct SourceResult {
    pub id: String,
    #[serde(default)] pub name: Option<String>,
    #[serde(default)] pub ok: bool,
    #[serde(default)] pub error: Option<String>,
    #[serde(default)] pub days: BTreeMap<String, DayFc>,
    #[serde(default)] pub hourly: BTreeMap<String, HourFc>,
    #[serde(default)] pub current: Option<CurrentFc>,
    #[serde(default)] pub stale: bool,
    #[serde(default)] pub updated: Option<String>,
    #[serde(default)] pub ts: Option<f64>,
}

impl SourceResult {
    fn named(id: &str, name: &str) -> SourceResult {
        SourceResult { id: id.to_string(), name: Some(name.to_string()), ..Default::default() }
    }
    pub fn name_or_id(&self) -> String {
        self.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| self.id.clone())
    }
}

// ------------------------------------------------------------------ helpers
fn num_str(s: &str) -> Option<f64> {
    s.trim().replace(',', ".").parse::<f64>().ok()
}

fn vnum(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => num_str(s),
        _ => None,
    }
}

fn vstr(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn clamp_slice(s: &str, a: usize, b: usize) -> &str {
    let mut a = a.min(s.len());
    while a > 0 && !s.is_char_boundary(a) {
        a -= 1;
    }
    let mut b = b.min(s.len()).max(a);
    while b > a && !s.is_char_boundary(b) {
        b -= 1;
    }
    &s[a..b]
}

fn truncate(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

pub fn fetch(url: &str, timeout_s: u64, headers: &[(&str, &str)]) -> Result<String, String> {
    let mut hs: Vec<(String, String)> = vec![
        ("User-Agent".into(), UA.into()),
        ("Accept".into(), "text/html,application/xhtml+xml,application/json;q=0.9,*/*;q=0.8".into()),
        ("Accept-Language".into(), "ru-RU,ru;q=0.9,en;q=0.8".into()),
    ];
    for (k, v) in headers {
        hs.retain(|(a, _)| !a.eq_ignore_ascii_case(k));
        hs.push((k.to_string(), v.to_string()));
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(StdDuration::from_secs(timeout_s))
        .connect_timeout(StdDuration::from_secs(12))
        .redirect(reqwest::redirect::Policy::limited(10))
        .build()
        .map_err(|e| format!("client error: {e}"))?;
    let mut req = client.get(url);
    for (k, v) in &hs {
        req = req.header(k.as_str(), v.as_str());
    }
    let resp = req.send().map_err(|e| format!("request error: {e}"))?;
    let status = resp.status();
    let bytes = resp.bytes().map_err(|e| format!("read error: {e}"))?;
    if !status.is_success() {
        return Err(format!("HTTP {}", status.as_u16()));
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn html_unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;
    while i < s.len() {
        let c = s[i..].chars().next().unwrap();
        if c == '&' {
            if let Some(rel) = s[i..].char_indices().take(12).find(|(_, ch)| *ch == ';').map(|(o, _)| o) {
                let semi = i + rel;
                let ent = &s[i + 1..semi];
                let rep: Option<String> = if let Some(num) = ent.strip_prefix('#') {
                    let code = if let Some(hex) = num.strip_prefix('x').or_else(|| num.strip_prefix('X')) {
                        u32::from_str_radix(hex, 16).ok()
                    } else {
                        num.parse::<u32>().ok()
                    };
                    code.and_then(char::from_u32).map(|c| c.to_string())
                } else {
                    match ent {
                        "amp" => Some("&".into()),
                        "lt" => Some("<".into()),
                        "gt" => Some(">".into()),
                        "quot" => Some("\"".into()),
                        "apos" => Some("'".into()),
                        "nbsp" => Some(" ".into()),
                        "laquo" => Some("«".into()),
                        "raquo" => Some("»".into()),
                        "hellip" => Some("…".into()),
                        "ndash" => Some("–".into()),
                        "mdash" => Some("—".into()),
                        "minus" => Some("−".into()),
                        "deg" => Some("°".into()),
                        "plusmn" => Some("±".into()),
                        "times" => Some("×".into()),
                        "middot" => Some("·".into()),
                        _ => None,
                    }
                };
                if let Some(r) = rep {
                    out.push_str(&r);
                    i = semi + 1;
                    continue;
                }
            }
            out.push('&');
            i += 1;
            continue;
        }
        out.push(c);
        i += c.len_utf8();
    }
    out
}

pub fn strip_tags(s: &str) -> String {
    let re_script = Regex::new(r"(?is)<script\b[^>]*>.*?</script>").unwrap();
    let re_style = Regex::new(r"(?is)<style\b[^>]*>.*?</style>").unwrap();
    let re_tag = Regex::new(r"<[^>]+>").unwrap();
    let re_ws = Regex::new(r"\s+").unwrap();
    let a = re_script.replace_all(s, " ");
    let b = re_style.replace_all(&a, " ");
    let c = re_tag.replace_all(&b, " ");
    let d = html_unescape(&c);
    let e = d.replace('\u{a0}', " ").replace('−', "-").replace('–', "-").replace('\u{2060}', "");
    re_ws.replace_all(&e, " ").into_owned()
}

fn month_num(name: &str) -> Option<u32> {
    match name.trim().to_lowercase().as_str() {
        "января" => Some(1), "февраля" => Some(2), "марта" => Some(3), "апреля" => Some(4),
        "мая" => Some(5), "июня" => Some(6), "июля" => Some(7), "августа" => Some(8),
        "сентября" => Some(9), "октября" => Some(10), "ноября" => Some(11), "декабря" => Some(12),
        _ => None,
    }
}

fn mkdate(day: &str, month_name: &str) -> Option<String> {
    let m = month_num(month_name)?;
    let now = today_local();
    let mut year = now.year();
    if (m as i32) < now.month() as i32 - 6 {
        year += 1;
    }
    let d = day.trim().parse::<u32>().ok()?;
    NaiveDate::from_ymd_opt(year, m, d).map(|d| d.format("%Y-%m-%d").to_string())
}

// ------------------------------------------------------------------ categories
pub fn cat_from_text(text: &str) -> Option<&'static str> {
    let t = text.to_lowercase();
    let has = |ws: &[&str]| ws.iter().any(|w| t.contains(w));
    if has(&["гроз", "thunder", "storm"]) {
        return Some("thunder");
    }
    if has(&["снег", "snow", "метел", "позем", "sleet", "снежн"]) {
        if has(&["дожд", "rain", "grains", "зерн"]) {
            return Some("sleet");
        }
        return Some("snow");
    }
    if has(&["переохл", "ледян", "freezing", "мокрый"]) {
        return Some("sleet");
    }
    if has(&["дожд", "rain", "drizzle", "морос"]) {
        return Some("rain");
    }
    if has(&["туман", "дымк", "fog", "mist"]) {
        return Some("fog");
    }
    if has(&["малооблач", "перемен", "с проясн", "partly"]) {
        return Some("partly");
    }
    if has(&["ясно", "безоблач", "солнеч", "clear", "sunny"]) {
        return Some("clear");
    }
    if has(&["пасмур", "облачн", "overcast", "облачно"]) {
        return Some("overcast");
    }
    None
}

fn wmo_desc(code: Option<i64>) -> (Option<&'static str>, &'static str) {
    let c = code.unwrap_or(-1);
    match c {
        0 => (Some("clear"), "Ясно"),
        1 => (Some("partly"), "Малооблачно"),
        2 => (Some("partly"), "Переменная облачность"),
        3 => (Some("overcast"), "Пасмурно"),
        45 | 48 => (Some("fog"), "Туман"),
        51 | 53 | 55 => (Some("fog"), "Морось"),
        56 | 57 => (Some("sleet"), "Переохлаждённая морось"),
        61 => (Some("rain"), "Небольшой дождь"),
        63 => (Some("rain"), "Дождь"),
        65 => (Some("rain"), "Сильный дождь"),
        66 | 67 => (Some("sleet"), "Переохлаждённый дождь"),
        71 => (Some("snow"), "Небольшой снег"),
        73 => (Some("snow"), "Снег"),
        75 => (Some("snow"), "Сильный снег"),
        77 => (Some("snow"), "Снежные зёрна"),
        80 => (Some("rain"), "Ливневый дождь"),
        81 => (Some("rain"), "Ливневый дождь"),
        82 => (Some("rain"), "Сильный ливень"),
        85 => (Some("snow"), "Ливневый снег"),
        86 => (Some("snow"), "Сильный снег"),
        95 | 96 | 99 => (Some("thunder"), "Гроза"),
        _ => (None, "—"),
    }
}

fn deg_to_dir(deg: f64) -> Option<String> {
    const DIRS: [&str; 8] = ["С", "СВ", "В", "ЮВ", "Ю", "ЮЗ", "З", "СЗ"];
    let idx = (((deg + 22.5) / 45.0).floor() as i64).rem_euclid(8) as usize;
    Some(DIRS[idx].to_string())
}

fn gis_dir(wd: Option<&str>) -> Option<String> {
    let n = wd?.trim().parse::<i64>().unwrap_or(0);
    const DIRS: [Option<&str>; 9] = [None, Some("С"), Some("СВ"), Some("В"), Some("ЮВ"), Some("Ю"), Some("ЮЗ"), Some("З"), Some("СЗ")];
    if n >= 1 && n <= 8 {
        DIRS[n as usize].map(str::to_string)
    } else {
        None
    }
}

fn symbol_desc(code: &str) -> (Option<&'static str>, &'static str) {
    let c = code.split('_').next().unwrap_or("");
    match c {
        "clearsky" => (Some("clear"), "Ясно"),
        "fair" => (Some("partly"), "Малооблачно"),
        "partlycloudy" => (Some("partly"), "Переменная облачность"),
        "cloudy" => (Some("overcast"), "Облачно"),
        "fog" => (Some("fog"), "Туман"),
        "lightrain" => (Some("rain"), "Небольшой дождь"),
        "rain" => (Some("rain"), "Дождь"),
        "heavyrain" => (Some("rain"), "Сильный дождь"),
        "lightrainshowers" => (Some("rain"), "Небольшой ливень"),
        "rainshowers" => (Some("rain"), "Ливень"),
        "heavyrainshowers" => (Some("rain"), "Сильный ливень"),
        "lightsleet" => (Some("sleet"), "Небольшой мокрый снег"),
        "sleet" => (Some("sleet"), "Мокрый снег"),
        "heavysleet" => (Some("sleet"), "Сильный мокрый снег"),
        "lightsnow" => (Some("snow"), "Небольшой снег"),
        "snow" => (Some("snow"), "Снег"),
        "heavysnow" => (Some("snow"), "Сильный снег"),
        "lightsnowshowers" => (Some("snow"), "Небольшой снегопад"),
        "snowshowers" => (Some("snow"), "Снегопад"),
        "heavysnowshowers" => (Some("snow"), "Сильный снегопад"),
        "thunderstorm" => (Some("thunder"), "Гроза"),
        "lightrainandthunder" => (Some("thunder"), "Гроза с дождём"),
        "rainandthunder" => (Some("thunder"), "Гроза с дождём"),
        _ => (None, "—"),
    }
}

fn most_common(items: &[String]) -> Option<String> {
    let mut counts: Vec<(String, usize)> = vec![];
    for it in items {
        if let Some(e) = counts.iter_mut().find(|(k, _)| k == it) {
            e.1 += 1;
        } else {
            counts.push((it.clone(), 1));
        }
    }
    let mut best: Option<(String, usize)> = None;
    for (k, c) in counts {
        if best.as_ref().map(|(_, bc)| c > *bc).unwrap_or(true) {
            best = Some((k, c));
        }
    }
    best.map(|(k, _)| k)
}

// ------------------------------------------------------------------ Open-Meteo
fn arr_at<'a>(arr: Option<&'a Vec<Value>>, i: usize) -> Option<&'a Value> {
    arr.and_then(|a| a.get(i))
}

fn src_open_meteo(city: &City, model: &str, label: &str, source_id: &str) -> Result<SourceResult, String> {
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={:.4}&longitude={:.4}&daily=temperature_2m_max,temperature_2m_min,precipitation_sum,precipitation_probability_max,wind_speed_10m_max,wind_direction_10m_dominant,weather_code&hourly=temperature_2m,apparent_temperature,precipitation_probability,wind_speed_10m,wind_direction_10m,weather_code&timezone=auto&forecast_days=10&models={model}",
        city.lat, city.lon
    );
    let body = fetch(&url, 25, &[])?;
    let j: Value = serde_json::from_str(&body).map_err(|e| format!("json error: {e}"))?;
    let mut days = BTreeMap::new();
    if let Some(d) = j.get("daily") {
        let times = d.get("time").and_then(|v| v.as_array());
        let wcode = d.get("weather_code").and_then(|v| v.as_array());
        let tmin = d.get("temperature_2m_min").and_then(|v| v.as_array());
        let tmax = d.get("temperature_2m_max").and_then(|v| v.as_array());
        let wmax = d.get("wind_speed_10m_max").and_then(|v| v.as_array());
        let wdir = d.get("wind_direction_10m_dominant").and_then(|v| v.as_array());
        let psum = d.get("precipitation_sum").and_then(|v| v.as_array());
        let pprob = d.get("precipitation_probability_max").and_then(|v| v.as_array());
        if let Some(times) = times {
            for (i, tv) in times.iter().enumerate() {
                let date = tv.as_str().unwrap_or("").to_string();
                let code = arr_at(wcode, i).and_then(|x| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64)));
                let (cat, desc) = wmo_desc(code);
                days.insert(
                    date,
                    DayFc {
                        tmin: vnum(arr_at(tmin, i)),
                        tmax: vnum(arr_at(tmax, i)),
                        desc: Some(desc.to_string()),
                        cat: cat.map(str::to_string),
                        wind: vnum(arr_at(wmax, i)).map(|w| w / 3.6),
                        wind_dir: vnum(arr_at(wdir, i)).and_then(deg_to_dir),
                        precip: vnum(arr_at(psum, i)),
                        precip_prob: vnum(arr_at(pprob, i)),
                    },
                );
            }
        }
    }
    let mut hourly = BTreeMap::new();
    if let Some(h) = j.get("hourly") {
        let times = h.get("time").and_then(|v| v.as_array());
        let wcode = h.get("weather_code").and_then(|v| v.as_array());
        let temp = h.get("temperature_2m").and_then(|v| v.as_array());
        let feels = h.get("apparent_temperature").and_then(|v| v.as_array());
        let prob = h.get("precipitation_probability").and_then(|v| v.as_array());
        let wind = h.get("wind_speed_10m").and_then(|v| v.as_array());
        let wdir = h.get("wind_direction_10m").and_then(|v| v.as_array());
        if let Some(times) = times {
            for (i, tv) in times.iter().enumerate() {
                let key: String = tv.as_str().unwrap_or("").chars().take(16).collect();
                let code = arr_at(wcode, i).and_then(|x| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64)));
                let (cat, desc) = wmo_desc(code);
                hourly.insert(
                    key,
                    HourFc {
                        temp: vnum(arr_at(temp, i)),
                        feels: vnum(arr_at(feels, i)),
                        prob: vnum(arr_at(prob, i)),
                        wind: vnum(arr_at(wind, i)).map(|w| w / 3.6),
                        wind_dir: vnum(arr_at(wdir, i)).and_then(deg_to_dir),
                        cat: cat.map(str::to_string),
                        desc: Some(desc.to_string()),
                    },
                );
            }
        }
    }
    let mut res = SourceResult::named(source_id, label);
    res.ok = true;
    res.days = days;
    res.hourly = hourly;
    Ok(res)
}

// ------------------------------------------------------------------ met.no
struct MetAcc {
    temps: Vec<f64>,
    winds: Vec<f64>,
    precip: f64,
    syms: Vec<String>,
    probs: Vec<f64>,
}

fn src_metno(city: &City) -> Result<SourceResult, String> {
    let url = format!("https://api.met.no/weatherapi/locationforecast/2.0/compact?lat={:.4}&lon={:.4}", city.lat, city.lon);
    let body = fetch(&url, 25, &[("User-Agent", "weather-live/1.0 (personal weather board)")])?;
    let j: Value = serde_json::from_str(&body).map_err(|e| format!("json error: {e}"))?;
    let ts = j.pointer("/properties/timeseries").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let ctz = city.tz_fixed();
    let today = Utc::now().with_timezone(&ctz).date_naive();
    let mut per: BTreeMap<String, MetAcc> = BTreeMap::new();
    let mut hourly = BTreeMap::new();
    let mut current: Option<CurrentFc> = None;
    for item in &ts {
        let tstr = item.get("time").and_then(|v| v.as_str()).unwrap_or("");
        let dt = match DateTime::parse_from_rfc3339(tstr) {
            Ok(d) => d.with_timezone(&ctz),
            Err(_) => continue,
        };
        let date = dt.format("%Y-%m-%d").to_string();
        let d = item.pointer("/data/instant/details");
        let temp = match vnum(d.and_then(|x| x.get("air_temperature"))) {
            Some(t) => t,
            None => continue,
        };
        let w = vnum(d.and_then(|x| x.get("wind_speed")));
        let acc = per.entry(date).or_insert_with(|| MetAcc { temps: vec![], winds: vec![], precip: 0.0, syms: vec![], probs: vec![] });
        acc.temps.push(temp);
        if let Some(w) = w {
            acc.winds.push(w);
        }
        let mut sym: Option<String> = None;
        let mut prob: Option<f64> = None;
        for nr in ["next_1_hours", "next_6_hours", "next_12_hours"] {
            if let Some(n) = item.pointer(&format!("/data/{nr}")) {
                if n.as_object().map(|o| !o.is_empty()).unwrap_or(false) {
                    if let Some(s) = n.pointer("/summary/symbol_code").and_then(|x| x.as_str()) {
                        sym = Some(s.to_string());
                    }
                    if let Some(pa) = n.pointer("/details/precipitation_amount").and_then(|x| x.as_f64()) {
                        if pa != 0.0 {
                            acc.precip += pa;
                        }
                    }
                    if let Some(pr) = n.pointer("/details/probability_of_precipitation").and_then(|x| x.as_f64()) {
                        prob = Some(pr);
                        acc.probs.push(pr);
                    }
                    break;
                }
            }
        }
        if let Some(s) = &sym {
            acc.syms.push(s.clone());
        }
        let (hcat, hdesc) = match &sym {
            Some(s) => {
                let (c, d) = symbol_desc(s);
                (c.map(str::to_string), d.to_string())
            }
            None => (None, "—".to_string()),
        };
        hourly.insert(
            dt.format("%Y-%m-%dT%H:00").to_string(),
            HourFc { temp: Some(temp), wind: w, feels: None, prob, cat: hcat, desc: Some(hdesc), wind_dir: None },
        );
        if current.is_none() && dt.date_naive() == today {
            current = Some(CurrentFc {
                temp: Some(temp),
                wind: w,
                desc: Some(symbol_desc(sym.as_deref().unwrap_or("")).1.to_string()),
                ..Default::default()
            });
        }
    }
    let mut days = BTreeMap::new();
    for (date, rec) in &per {
        if rec.temps.len() < 4 {
            continue;
        }
        let (cat, desc) = match most_common(&rec.syms) {
            Some(most) => {
                let (c, d) = symbol_desc(&most);
                (c.map(str::to_string), d.to_string())
            }
            None => (None, "—".to_string()),
        };
        days.insert(
            date.clone(),
            DayFc {
                tmin: rec.temps.iter().cloned().reduce(f64::min),
                tmax: rec.temps.iter().cloned().reduce(f64::max),
                desc: Some(desc),
                cat,
                wind: rec.winds.iter().cloned().reduce(f64::max),
                wind_dir: None,
                precip: Some(rec.precip),
                precip_prob: rec.probs.iter().cloned().reduce(f64::max),
            },
        );
    }
    let mut res = SourceResult::named("metno", "yr.no / Met.no");
    res.ok = true;
    res.days = days;
    res.hourly = hourly;
    res.current = current;
    Ok(res)
}

// ------------------------------------------------------------------ wttr.in
/// wttr.in with lang=ru puts the Russian text into lang_ru.value; weatherDesc stays English.
fn wttr_desc(obj: &Value) -> String {
    let pick = |key: &str| -> Option<String> {
        let v = obj.get(key)?;
        let v = if let Some(a) = v.as_array() { a.first()? } else { v };
        v.get("value")
            .and_then(|x| x.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    pick("lang_ru").or_else(|| pick("weatherDesc")).unwrap_or_default()
}

fn src_wttr(city: &City) -> Result<SourceResult, String> {
    let slug = if cities::is_default(city) { "Sarapul".to_string() } else { format!("{:.4},{:.4}", city.lat, city.lon) };
    let url = format!("https://wttr.in/{slug}?format=j1&lang=ru");
    let body = fetch(&url, 30, &[])?;
    let j: Value = serde_json::from_str(&body).map_err(|e| format!("json error: {e}"))?;
    let mut days = BTreeMap::new();
    let mut hourly = BTreeMap::new();
    if let Some(weather) = j.get("weather").and_then(|v| v.as_array()) {
        for w in weather {
            let date = w.get("date").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if date.is_empty() {
                continue;
            }
            let hrs = w.get("hourly").and_then(|v| v.as_array()).cloned().unwrap_or_default();
            let mut winds: Vec<f64> = vec![];
            let mut probs: Vec<f64> = vec![];
            let mut syms: Vec<String> = vec![];
            let mut temps: Vec<f64> = vec![];
            for h in &hrs {
                let t = vnum(h.get("tempC"));
                if let Some(t) = t {
                    temps.push(t);
                }
                let ws = vnum(h.get("windspeedKmph"));
                if let Some(ws) = ws {
                    winds.push(ws / 3.6);
                }
                let p = vnum(h.get("chanceofrain")).unwrap_or(0.0);
                let p2 = vnum(h.get("chanceofsnow")).unwrap_or(0.0);
                probs.push(p.max(p2));
                let d = wttr_desc(h);
                if !d.is_empty() {
                    syms.push(d.clone());
                }
                let hh = vstr(h.get("time")).and_then(|s| s.trim().parse::<i64>().ok()).unwrap_or(0) / 100;
                hourly.insert(
                    format!("{date}T{hh:02}:00"),
                    HourFc {
                        temp: t,
                        feels: vnum(h.get("FeelsLikeC")),
                        prob: Some(p.max(p2)),
                        wind: ws.map(|w| w / 3.6),
                        wind_dir: h.get("winddir16Point").and_then(|v| v.as_str()).map(str::to_string),
                        cat: cat_from_text(&d).map(str::to_string),
                        desc: Some(if d.is_empty() { "—".to_string() } else { d.clone() }),
                    },
                );
            }
            let mut tmin = vnum(w.get("mintempC"));
            let mut tmax = vnum(w.get("maxtempC"));
            if tmin.is_none() && !temps.is_empty() {
                tmin = temps.iter().cloned().reduce(f64::min);
                tmax = temps.iter().cloned().reduce(f64::max);
            }
            let desc = most_common(&syms).unwrap_or_else(|| "—".to_string());
            days.insert(
                date.clone(),
                DayFc {
                    tmin,
                    tmax,
                    desc: Some(desc.clone()),
                    cat: cat_from_text(&desc).map(str::to_string),
                    wind: winds.iter().cloned().reduce(f64::max),
                    wind_dir: hrs.first().and_then(|h| h.get("winddir16Point")).and_then(|v| v.as_str()).map(str::to_string),
                    precip: None,
                    precip_prob: probs.iter().cloned().reduce(f64::max),
                },
            );
        }
    }
    let mut current: Option<CurrentFc> = None;
    if let Some(cc) = j.get("current_condition").and_then(|v| v.as_array()).and_then(|a| a.first()) {
        if cc.as_object().map(|o| !o.is_empty()).unwrap_or(false) {
            let ws = vnum(cc.get("windspeedKmph"));
            let pres = vnum(cc.get("pressure"));
            current = Some(CurrentFc {
                temp: vnum(cc.get("temp_C")),
                feels: vnum(cc.get("FeelsLikeC")),
                desc: {
                    let d = wttr_desc(cc);
                    if d.is_empty() { None } else { Some(d) }
                },
                wind: ws.map(|w| w / 3.6),
                wind_dir: cc.get("winddir16Point").and_then(|v| v.as_str()).map(str::to_string),
                humidity: vnum(cc.get("humidity")),
                pressure: pres.filter(|p| *p != 0.0).map(|p| (p * 0.75006).round()),
                observed: None,
            });
        }
    }
    let mut res = SourceResult::named("wttr", "WorldWeatherOnline (wttr.in)");
    res.ok = true;
    res.days = days;
    res.hourly = hourly;
    res.current = current;
    Ok(res)
}

// ------------------------------------------------------------------ Gismeteo
fn xml_attrs(s: &str) -> Vec<(String, String)> {
    let re = Regex::new(r#"([\w:-]+)="([^"]*)""#).unwrap();
    re.captures_iter(s).map(|c| (c[1].to_string(), html_unescape(&c[2]))).collect()
}
fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

fn src_gismeteo() -> Result<SourceResult, String> {
    let body = fetch("https://services.gismeteo.ru/inform-service/inf_chrome/forecast/?city=4510&lang=ru", 25, &[])?;
    let re_day = Regex::new(r"(?s)<day\b([^>]*)>(.*?)</day>").unwrap();
    let re_fc = Regex::new(r"(?s)<forecast\b([^>]*)>\s*<values\b([^>]*)>").unwrap();
    let mut days = BTreeMap::new();
    let mut hourly = BTreeMap::new();
    for c in re_day.captures_iter(&body) {
        let ad = xml_attrs(&c[1]);
        let date = attr(&ad, "date").unwrap_or("").to_string();
        for f in re_fc.captures_iter(&c[2]) {
            let af = xml_attrs(&f[1]);
            let valid = attr(&af, "valid").unwrap_or("");
            if valid.is_empty() {
                continue;
            }
            let av = xml_attrs(&f[2]);
            let dsc = attr(&av, "descr").unwrap_or("—").to_string();
            let key: String = valid.chars().take(16).collect();
            hourly.insert(
                key,
                HourFc {
                    temp: attr(&av, "t").and_then(num_str),
                    feels: attr(&av, "hi").and_then(num_str),
                    prob: None,
                    wind: attr(&av, "ws").and_then(num_str),
                    wind_dir: gis_dir(attr(&av, "wd")),
                    cat: cat_from_text(&dsc).map(str::to_string),
                    desc: Some(dsc),
                },
            );
        }
        let tmin = attr(&ad, "tmin").and_then(num_str);
        let tmax = attr(&ad, "tmax").and_then(num_str);
        if date.is_empty() || tmin.is_none() || tmax.is_none() {
            continue;
        }
        let desc = attr(&ad, "descr").unwrap_or("—").to_string();
        days.insert(
            date,
            DayFc {
                tmin,
                tmax,
                desc: Some(desc.clone()),
                cat: cat_from_text(&desc).map(str::to_string),
                wind: attr(&ad, "ws").and_then(num_str),
                wind_dir: gis_dir(attr(&ad, "wd")),
                precip: attr(&ad, "prflt").and_then(num_str),
                precip_prob: None,
            },
        );
    }
    let mut current: Option<CurrentFc> = None;
    let re_fact = Regex::new(r"(?s)<fact\b([^>]*)>(.*?)</fact>").unwrap();
    if let Some(c) = re_fact.captures(&body) {
        let af = xml_attrs(&c[1]);
        let re_values = Regex::new(r"<values\b([^>]*)>").unwrap();
        if let Some(v) = re_values.captures(&c[2]) {
            let av = xml_attrs(&v[1]);
            current = Some(CurrentFc {
                temp: attr(&av, "t").and_then(num_str),
                feels: attr(&av, "hi").and_then(num_str),
                desc: attr(&av, "descr").map(str::to_string),
                wind: attr(&av, "ws").and_then(num_str),
                wind_dir: gis_dir(attr(&av, "wd")),
                humidity: attr(&av, "hum").and_then(num_str),
                pressure: attr(&av, "p").and_then(num_str),
                observed: attr(&af, "valid").map(str::to_string),
            });
        }
    }
    let mut res = SourceResult::named("gismeteo", "Gismeteo");
    res.ok = true;
    res.days = days;
    res.hourly = hourly;
    res.current = current;
    Ok(res)
}

// ------------------------------------------------------------------ world-weather.ru
fn src_worldweather() -> Result<SourceResult, String> {
    let html = fetch("https://world-weather.ru/pogoda/russia/sarapul/", 25, &[])?;
    let t = strip_tags(&html);
    let re_h = Regex::new(r"(Понедельник|Вторник|Среда|Четверг|Пятница|Суббота|Воскресенье)\s*,\s*(\d{1,2})\s+(января|февраля|марта|апреля|мая|июня|июля|августа|сентября|октября|ноября|декабря)\s+").unwrap();
    let re_slot = Regex::new(r"(?:Ночь|Утро|День|Вечер)\s+(-?\d+)°\s+(-?\d+)°\s+(\d+)%\s+(\d+)\s+([\d.]+)\s+(\d+)%").unwrap();
    let heads: Vec<(usize, usize, String, String)> = re_h
        .captures_iter(&t)
        .map(|c| {
            let m = c.get(0).unwrap();
            (m.start(), m.end(), c[2].to_string(), c[3].to_string())
        })
        .collect();
    let mut days = BTreeMap::new();
    for (idx, (_, end, day, mon)) in heads.iter().enumerate() {
        let next_start = heads.get(idx + 1).map(|h| h.0).unwrap_or(t.len());
        let body_end = (end + 900).min(next_start).min(t.len());
        let body = clamp_slice(&t, *end, body_end);
        let date = match mkdate(day, mon) {
            Some(d) => d,
            None => continue,
        };
        let mut temps: Vec<i64> = vec![];
        let mut probs: Vec<i64> = vec![];
        let mut winds: Vec<f64> = vec![];
        for c in re_slot.captures_iter(body) {
            temps.push(c[1].parse::<i64>().unwrap_or(0));
            probs.push(c[3].parse::<i64>().unwrap_or(0));
            winds.push(c[5].parse::<f64>().unwrap_or(0.0));
        }
        if temps.is_empty() {
            continue;
        }
        let maxp = probs.iter().cloned().max().unwrap_or(0);
        days.insert(
            date,
            DayFc {
                tmin: temps.iter().min().map(|v| *v as f64),
                tmax: temps.iter().max().map(|v| *v as f64),
                desc: Some(if maxp < 30 { "—".to_string() } else { "Осадки возможны".to_string() }),
                cat: if maxp >= 60 { Some("snow".to_string()) } else { None },
                wind: winds.iter().cloned().reduce(f64::max),
                wind_dir: None,
                precip: None,
                precip_prob: Some(maxp as f64),
            },
        );
    }
    if days.is_empty() {
        return Err("world-weather: no day blocks parsed".into());
    }
    let mut res = SourceResult::named("worldweather", "World-Weather.ru");
    res.ok = true;
    res.days = days;
    Ok(res)
}

// ------------------------------------------------------------------ mail.ru
fn src_mailru() -> Result<SourceResult, String> {
    let html = fetch("https://pogoda.mail.ru/prognoz/sarapul/", 25, &[])?;
    let t = strip_tags(&html);
    let re_h = Regex::new(r"(?i)(Пн|Вт|Ср|Чт|Пт|Сб|Вс)\s+(\d{1,2})\s+(января|февраля|марта|апреля|мая|июня|июля|августа|сентября|октября|ноября|декабря)").unwrap();
    let heads: Vec<(usize, usize, String, String)> = re_h
        .captures_iter(&t)
        .map(|c| {
            let m = c.get(0).unwrap();
            (m.start(), m.end(), c[2].to_string(), c[3].to_string())
        })
        .collect();
    let re_body = Regex::new(r"(?i)^\s*(-?\d+)\s*°\s+(-?\d+)\s*°\s*([а-яёa-z][а-яёa-z ,\-]{0,40})?").unwrap();
    let mut days = BTreeMap::new();
    for (idx, (_, end, day, mon)) in heads.iter().enumerate() {
        let next_start = heads.get(idx + 1).map(|h| h.0).unwrap_or(t.len());
        let mut body = clamp_slice(&t, *end, next_start);
        if let Some(p) = body.find("Прогноз") {
            body = &body[..p];
        }
        let date = match mkdate(day, mon) {
            Some(d) => d,
            None => continue,
        };
        let c = match re_body.captures(body) {
            Some(c) => c,
            None => continue,
        };
        let hi = c[1].parse::<f64>().ok();
        let lo = c[2].parse::<f64>().ok();
        let desc = c.get(3).map(|m| m.as_str().trim_matches(|ch| ch == ' ' || ch == ',').to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "—".to_string());
        days.insert(
            date,
            DayFc {
                tmin: lo,
                tmax: hi,
                desc: Some(desc.clone()),
                cat: cat_from_text(&desc).map(str::to_string),
                wind: None,
                wind_dir: None,
                precip: None,
                precip_prob: None,
            },
        );
    }
    if days.is_empty() {
        return Err("mail.ru: no days parsed".into());
    }
    let mut res = SourceResult::named("mailru", "Mail.ru Погода");
    res.ok = true;
    res.days = days;
    Ok(res)
}

// ------------------------------------------------------------------ RP5
fn src_rp5() -> Result<SourceResult, String> {
    let url = "https://rp5.ru/%D0%9F%D0%BE%D0%B3%D0%BE%D0%B4%D0%B0_%D0%B2_%D0%A1%D0%B0%D1%80%D0%B0%D0%BF%D1%83%D0%BB%D0%B5";
    let h = fetch(url, 25, &[])?;
    let i = h.find("id=\"forecastTable\"").ok_or_else(|| "rp5: forecastTable not found".to_string())?;
    let seg = clamp_slice(&h, i, i + 300_000);
    let re_date_row = Regex::new(r#"(?s)<tr class="forecastDate">(.*?)</tr>"#).unwrap();
    if !re_date_row.is_match(seg) {
        return Err("rp5: date row not found".into());
    }
    let re_time_row = Regex::new(r#"(?s)<tr class="forecastTime">(.*?)</tr>"#).unwrap();
    let re_hour = Regex::new(r#"<td class="(?:n|n2|d2)[^"]*">\s*(\d{1,2})\s*</td>"#).unwrap();
    let hours: Vec<i64> = re_time_row
        .captures(seg)
        .map(|c| re_hour.captures_iter(&c[1]).filter_map(|x| x[1].parse::<i64>().ok()).collect())
        .unwrap_or_default();
    let ti = seg.find("class=\"t_temperature\"").ok_or_else(|| "rp5: temperature row not found".to_string())?;
    let tstart = seg[..ti].rfind("<tr").ok_or_else(|| "rp5: temperature row start not found".to_string())?;
    let tend = seg[ti..].find("</tr>").map(|x| ti + x).ok_or_else(|| "rp5: temperature row end not found".to_string())?;
    let row = &seg[tstart..tend];
    let re_temp = Regex::new(r#"class="t_0"><b>(-?\d+)</b>"#).unwrap();
    let temps: Vec<i64> = re_temp.captures_iter(row).filter_map(|c| c[1].parse::<i64>().ok()).collect();
    if temps.is_empty() {
        return Err("rp5: no temperatures parsed".into());
    }
    let n = temps.len().min(hours.len());
    if n < 4 {
        return Err(format!("rp5: too few slots ({n})"));
    }
    let mut per: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    let mut hourly = BTreeMap::new();
    let mut date = today_local();
    let mut prev_hour: Option<i64> = None;
    for k in 0..n {
        let hr = hours[k];
        if let Some(ph) = prev_hour {
            if hr <= ph {
                date += Duration::days(1);
            }
        }
        prev_hour = Some(hr);
        let diso = date.format("%Y-%m-%d").to_string();
        per.entry(diso.clone()).or_default().push(temps[k]);
        hourly.insert(
            format!("{diso}T{hr:02}:00"),
            HourFc {
                temp: Some(temps[k] as f64),
                feels: None,
                prob: None,
                wind: None,
                wind_dir: None,
                cat: None,
                desc: Some("—".to_string()),
            },
        );
    }
    let mut days = BTreeMap::new();
    for (diso, vals) in &per {
        if vals.len() < 2 {
            continue;
        }
        days.insert(
            diso.clone(),
            DayFc {
                tmin: vals.iter().min().map(|v| *v as f64),
                tmax: vals.iter().max().map(|v| *v as f64),
                desc: Some("—".to_string()),
                cat: None,
                wind: None,
                wind_dir: None,
                precip: None,
                precip_prob: None,
            },
        );
    }
    if days.is_empty() {
        return Err("rp5: no days built".into());
    }
    let mut res = SourceResult::named("rp5", "РП5 (rp5.ru)");
    res.ok = true;
    res.days = days;
    res.hourly = hourly;
    Ok(res)
}

// ------------------------------------------------------------------ registry
type SrcFn = fn(&City) -> Result<SourceResult, String>;

fn src_om_icon(c: &City) -> Result<SourceResult, String> {
    src_open_meteo(c, "icon_seamless", "Open-Meteo ICON", "om_icon")
}
fn src_om_ecmwf(c: &City) -> Result<SourceResult, String> {
    src_open_meteo(c, "ecmwf_ifs025", "Open-Meteo ECMWF", "om_ecmwf")
}
fn src_om_gfs(c: &City) -> Result<SourceResult, String> {
    src_open_meteo(c, "gfs_seamless", "Open-Meteo GFS", "om_gfs")
}

/// Sources available for this city. Only Sarapul has site-specific slugs for the
/// Russian portals; everywhere else we use the coordinate-based APIs.
pub fn source_list(city: &City) -> Vec<(&'static str, &'static str, SrcFn)> {
    let mut v: Vec<(&'static str, &'static str, SrcFn)> = Vec::new();
    if cities::is_default(city) {
        v.push(("gismeteo", "Gismeteo", |_c| src_gismeteo()));
        v.push(("rp5", "РП5 (rp5.ru)", |_c| src_rp5()));
        v.push(("worldweather", "World-Weather.ru", |_c| src_worldweather()));
        v.push(("mailru", "Mail.ru Погода", |_c| src_mailru()));
    }
    v.push(("wttr", "WorldWeatherOnline (wttr.in)", src_wttr));
    v.push(("metno", "yr.no / Met.no", src_metno));
    v.push(("om_icon", "Open-Meteo ICON", src_om_icon));
    v.push(("om_ecmwf", "Open-Meteo ECMWF", src_om_ecmwf));
    v.push(("om_gfs", "Open-Meteo GFS", src_om_gfs));
    v
}

pub fn fetch_all(city: &City) -> BTreeMap<String, SourceResult> {
    let jobs = source_list(city);
    let city = city.clone();
    let mut handles = vec![];
    for (id, name, f) in jobs {
        let city = city.clone();
        handles.push(std::thread::spawn(move || match f(&city) {
            Ok(mut r) => {
                r.ok = true;
                r.error = None;
                if r.name.is_none() {
                    r.name = Some(name.to_string());
                }
                r
            }
            Err(e) => {
                eprintln!("[weather] source {id} failed: {e}");
                SourceResult {
                    id: id.to_string(),
                    name: Some(name.to_string()),
                    ok: false,
                    error: Some(format!("Error: {}", truncate(&e, 200))),
                    ..Default::default()
                }
            }
        }));
    }
    let mut out = BTreeMap::new();
    for h in handles {
        if let Ok(r) = h.join() {
            out.insert(r.id.clone(), r);
        }
    }
    out
}
