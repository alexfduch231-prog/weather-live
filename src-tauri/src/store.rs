//! Shared application state, per-city cache persistence and the background refresh loop.
use crate::aggregate::aggregate;
use crate::cities::{self, City};
use crate::sources::{self, fetch_all, SourceResult};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const STALE_MAX: f64 = 6.0 * 3600.0;

struct Inner {
    city_id: u32,
    payload: Option<Value>,
    last_error: Option<String>,
    next_refresh_ts: i64,
    refreshing: bool,
    /// A different city was selected while a refresh was running.
    pending: bool,
}

pub struct AppState {
    inner: Mutex<Inner>,
    pub dir: PathBuf,
    pub refresh_sec: u64,
}

fn now_f() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

impl AppState {
    pub fn new(dir: PathBuf) -> Self {
        let refresh_sec = std::env::var("WEATHER_REFRESH_SEC")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|v| *v >= 30)
            .unwrap_or(900);
        let cfg_path = dir.join("config.json");
        let mut city_id = cities::default_city().id;
        if let Ok(txt) = fs::read_to_string(&cfg_path) {
            if let Ok(v) = serde_json::from_str::<Value>(&txt) {
                if let Some(id) = v.get("city_id").and_then(|x| x.as_u64()) {
                    if cities::find(id as u32).is_some() {
                        city_id = id as u32;
                    }
                }
            }
        }
        AppState {
            inner: Mutex::new(Inner {
                city_id,
                payload: None,
                last_error: None,
                next_refresh_ts: 0,
                refreshing: false,
                pending: false,
            }),
            dir,
            refresh_sec,
        }
    }

    fn latest_path(&self, city_id: u32) -> PathBuf {
        self.dir.join(format!("latest_{city_id}.json"))
    }
    fn sources_path(&self, city_id: u32) -> PathBuf {
        self.dir.join(format!("sources_{city_id}.json"))
    }

    pub fn current_city(&self) -> City {
        let id = self.inner.lock().unwrap().city_id;
        cities::find(id).cloned().unwrap_or_else(|| cities::default_city().clone())
    }

    fn save_config(&self) {
        let id = self.inner.lock().unwrap().city_id;
        let txt = serde_json::json!({ "city_id": id }).to_string();
        let _ = fs::write(self.dir.join("config.json"), txt);
    }

    /// Load the cached payload of a city (legacy latest.json is accepted for the default city).
    fn load_cache(&self, city_id: u32) -> Option<Value> {
        let mut paths = vec![self.latest_path(city_id)];
        if city_id == cities::default_city().id {
            paths.push(self.dir.join("latest.json"));
        }
        let allowed: Vec<&'static str> = cities::find(city_id)
            .map(|c| sources::source_list(c).into_iter().map(|(id, _, _)| id).collect())
            .unwrap_or_default();
        for p in paths {
            if let Ok(txt) = fs::read_to_string(&p) {
                if let Ok(v) = serde_json::from_str::<Value>(&txt) {
                    if v.get("days").is_none() {
                        continue;
                    }
                    // A cache written by an older build may list sources that are no longer used
                    // (e.g. Sinoptik): drop it so the payload is rebuilt from the current source set.
                    let stale_sources = v
                        .get("sources")
                        .and_then(|x| x.as_array())
                        .map(|list| {
                            list.iter().any(|s| {
                                s.get("id")
                                    .and_then(|id| id.as_str())
                                    .map(|id| !allowed.contains(&id))
                                    .unwrap_or(false)
                            })
                        })
                        .unwrap_or(false);
                    if stale_sources {
                        continue;
                    }
                    return Some(v);
                }
            }
        }
        None
    }

    /// Switch the active city: drop the old payload, load the new city cache if it is fresh,
    /// and make sure a refresh is scheduled.
    pub fn set_city(self: &Arc<Self>, id: u32) -> bool {
        let Some(city) = cities::find(id) else { return false };
        let city_id = city.id;
        {
            let mut g = self.inner.lock().unwrap();
            if g.city_id == city_id {
                return true;
            }
            g.city_id = city_id;
            g.payload = None;
            g.last_error = None;
            g.next_refresh_ts = 0;
            g.pending = true;
        }
        self.save_config();
        if let Some(v) = self.load_cache(city_id) {
            let gen_ts = v.get("generated_ts").and_then(|x| x.as_i64()).unwrap_or(0);
            let now = sources::now_ts();
            if gen_ts > 0 && now - gen_ts < self.refresh_sec as i64 {
                let mut g = self.inner.lock().unwrap();
                if g.city_id == city_id && g.payload.is_none() {
                    g.payload = Some(v);
                    g.next_refresh_ts = gen_ts + self.refresh_sec as i64;
                    g.pending = false;
                }
            }
        }
        self.start_refresh();
        true
    }

    /// Load cached payload; if it is fresh, use it; otherwise refresh right away.
    /// Then start the periodic refresh thread.
    pub fn init(self: &Arc<Self>) {
        let _ = fs::create_dir_all(&self.dir);
        let city_id = self.inner.lock().unwrap().city_id;
        if let Some(v) = self.load_cache(city_id) {
            let gen_ts = v.get("generated_ts").and_then(|x| x.as_i64()).unwrap_or(0);
            let now = sources::now_ts();
            if gen_ts > 0 && now - gen_ts < self.refresh_sec as i64 {
                let mut g = self.inner.lock().unwrap();
                g.payload = Some(v);
                g.next_refresh_ts = gen_ts + self.refresh_sec as i64;
            }
        }
        let fresh = self.inner.lock().unwrap().payload.is_some();
        let city = self.current_city();
        eprintln!(
            "[weather] init: city={} (id {}) cached={} refresh_sec={} dir={}",
            city.name,
            city.id,
            fresh,
            self.refresh_sec,
            self.dir.display()
        );
        let st = self.clone();
        let _ = thread::Builder::new().name("weather-loop".into()).spawn(move || {
            if !fresh {
                st.refresh();
            }
            loop {
                thread::sleep(Duration::from_secs(st.refresh_sec));
                st.refresh();
            }
        });
    }

    fn claim(&self) -> bool {
        let mut g = self.inner.lock().unwrap();
        if g.refreshing {
            return false;
        }
        g.refreshing = true;
        g.pending = false;
        true
    }

    fn finish_refresh(self: &Arc<Self>) {
        {
            let mut g = self.inner.lock().unwrap();
            g.refreshing = false;
        }
        // A city switch happened while we were fetching — run the refresh for it now.
        let need = self.inner.lock().unwrap().pending;
        if need {
            self.start_refresh();
        }
    }

    /// Blocking refresh (used by the loop thread and selftest).
    pub fn refresh(self: &Arc<Self>) {
        if !self.claim() {
            return;
        }
        let res = catch_unwind(AssertUnwindSafe(|| self.do_refresh()));
        if res.is_err() {
            let mut g = self.inner.lock().unwrap();
            g.last_error = Some("refresh panic".into());
        }
        self.finish_refresh();
    }

    /// Start an async refresh in a background thread; returns false if one is already running.
    pub fn start_refresh(self: &Arc<Self>) -> bool {
        if !self.claim() {
            return false;
        }
        let st = self.clone();
        let spawned = thread::Builder::new().name("weather-refresh".into()).spawn(move || {
            let res = catch_unwind(AssertUnwindSafe(|| st.do_refresh()));
            if res.is_err() {
                let mut g = st.inner.lock().unwrap();
                g.last_error = Some("refresh panic".into());
            }
            st.finish_refresh();
        });
        if spawned.is_err() {
            self.finish_refresh();
            return false;
        }
        true
    }

    pub fn snapshot(&self) -> (Option<Value>, bool, Option<String>, i64, u64) {
        let g = self.inner.lock().unwrap();
        let next = if g.next_refresh_ts > 0 {
            g.next_refresh_ts
        } else {
            sources::now_ts() + self.refresh_sec as i64
        };
        (g.payload.clone(), g.refreshing, g.last_error.clone(), next, self.refresh_sec)
    }

    fn load_prev_sources(&self, city_id: u32) -> BTreeMap<String, SourceResult> {
        let mut out = BTreeMap::new();
        let mut paths = vec![self.sources_path(city_id)];
        if city_id == cities::default_city().id {
            paths.push(self.dir.join("sources.json"));
        }
        for p in paths {
            if let Ok(txt) = fs::read_to_string(&p) {
                if let Ok(m) = serde_json::from_str::<BTreeMap<String, SourceResult>>(&txt) {
                    out = m;
                    break;
                }
            }
        }
        out
    }

    fn do_refresh(&self) {
        let now = now_f();
        let city = self.current_city();
        let fresh_res = fetch_all(&city);
        let prev = self.load_prev_sources(city.id);
        let mut merged: BTreeMap<String, SourceResult> = BTreeMap::new();
        let updated_str = chrono::Utc::now()
            .with_timezone(&city.tz_fixed())
            .format("%Y-%m-%dT%H:%M:%S")
            .to_string();
        for (id, mut r) in fresh_res {
            if r.ok {
                r.stale = false;
                r.updated = Some(updated_str.clone());
                r.ts = Some(now);
                merged.insert(id, r);
                continue;
            }
            let can_reuse = prev.get(&id).map(|p| {
                p.ok && !p.days.is_empty() && now - p.ts.unwrap_or(0.0) < STALE_MAX
            }).unwrap_or(false);
            if can_reuse {
                let mut old = prev.get(&id).cloned().unwrap();
                old.ok = true;
                old.stale = true;
                old.error = r.error;
                merged.insert(id, old);
            } else {
                let mut failed = SourceResult::default();
                failed.id = id.clone();
                failed.name = r.name;
                failed.ok = false;
                failed.error = r.error;
                merged.insert(id, failed);
            }
        }
        if let Ok(txt) = serde_json::to_string(&merged) {
            let _ = fs::write(self.sources_path(city.id), txt);
        }
        let mut payload = aggregate(&merged, 8, &city);
        let ok_count = merged.values().filter(|r| r.ok).count();
        let total = merged.len();
        let days_len = payload.get("days").and_then(|d| d.as_array()).map(|a| a.len()).unwrap_or(0);
        let now_i = sources::now_ts();
        let next = now_i + self.refresh_sec as i64;
        if let Some(o) = payload.as_object_mut() {
            o.insert("refresh_sec".into(), serde_json::json!(self.refresh_sec));
            o.insert("next_refresh_ts".into(), serde_json::json!(next));
            o.insert("ok_count".into(), serde_json::json!(ok_count));
        }
        let write_res = serde_json::to_string(&payload)
            .map_err(|e| e.to_string())
            .and_then(|txt| fs::write(self.latest_path(city.id), txt).map_err(|e| e.to_string()));
        let all_failed = ok_count == 0;
        let mut g = self.inner.lock().unwrap();
        // The user may have switched cities while we were fetching — do not show stale data.
        if g.city_id != city.id {
            eprintln!("[weather] refresh of {} finished after city switch, discarded", city.name);
            return;
        }
        match write_res {
            Ok(()) => {
                g.payload = Some(payload);
                g.last_error = if all_failed { Some("нет доступных источников".into()) } else { None };
            }
            Err(e) => {
                g.last_error = Some(format!("cache write failed: {e}"));
                if g.payload.is_none() || !all_failed {
                    g.payload = Some(payload);
                }
            }
        }
        g.next_refresh_ts = next;
        eprintln!("[weather] refresh done: {} (id {}) {ok_count}/{total} sources, {days_len} days", city.name, city.id);
    }
}