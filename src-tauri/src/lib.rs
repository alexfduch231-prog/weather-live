mod aggregate;
mod cities;
mod sources;
mod store;
mod update;

use serde_json::{json, Value};
use std::sync::Arc;
use store::AppState;
use tauri::{Manager, State, WebviewUrl};

fn city_json(c: &cities::City) -> Value {
    json!({
        "id": c.id,
        "name": c.name,
        "region": c.region_full(),
        "lat": c.lat,
        "lon": c.lon,
        "pop": c.pop,
        "tz": c.tz,
        "tz_label": c.tz_label(),
    })
}

#[tauri::command]
fn get_weather(state: State<'_, Arc<AppState>>) -> Value {
    let (payload, refreshing, last_error, next_refresh_ts, refresh_sec) = state.snapshot();
    match payload {
        None => {
            let c = state.current_city();
            json!({
                "error": "warming up",
                "refreshing": refreshing,
                "last_error": last_error,
                "server_ts": sources::now_ts(),
                "city_id": c.id,
                "city": c.name,
                "region": c.region_full(),
                "timezone": c.tz_label(),
                "tz_offset": c.tz,
            })
        }
        Some(mut p) => {
            if let Some(o) = p.as_object_mut() {
                o.insert("refreshing".into(), json!(refreshing));
                o.insert("last_error".into(), json!(last_error));
                o.insert("server_ts".into(), json!(sources::now_ts()));
                o.insert("next_refresh_ts".into(), json!(next_refresh_ts));
                o.insert("refresh_sec".into(), json!(refresh_sec));
            }
            p
        }
    }
}

#[tauri::command]
fn refresh_weather(state: State<'_, Arc<AppState>>) -> Value {
    let started = state.start_refresh();
    json!({"ok": true, "started": started})
}

/// Switch the active city; the new forecast is fetched in the background.
#[tauri::command]
fn set_city(state: State<'_, Arc<AppState>>, id: u32) -> Value {
    let ok = state.set_city(id);
    let c = state.current_city();
    json!({"ok": ok, "city": city_json(&c)})
}

/// Search the bundled Russian cities dataset (empty query returns the most populous).
#[tauri::command]
fn search_cities(query: String, limit: Option<usize>) -> Value {
    let n = limit.unwrap_or(50).clamp(1, 200);
    let q = query.trim();
    let list: Vec<Value> = if q.is_empty() {
        cities::all().iter().take(n).map(city_json).collect()
    } else {
        cities::search(q, n).into_iter().map(city_json).collect()
    };
    json!({"count": list.len(), "total": cities::all().len(), "cities": list})
}

/// Current city of the session (used by the header on first paint).
#[tauri::command]
fn current_city(state: State<'_, Arc<AppState>>) -> Value {
    city_json(&state.current_city())
}

fn pick_data_dir(app: &tauri::App) -> std::path::PathBuf {
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(d) = app.path().app_data_dir() {
        candidates.push(d);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(p) = exe.parent() {
            candidates.push(p.join("weather-live-data"));
        }
    }
    candidates.push(std::env::temp_dir().join("weather-live-data"));
    for c in &candidates {
        if std::fs::create_dir_all(c).is_ok() {
            let probe = c.join(".write-probe");
            if std::fs::write(&probe, b"ok").is_ok() {
                let _ = std::fs::remove_file(&probe);
                eprintln!("[weather] data dir: {}", c.display());
                return c.clone();
            }
        }
    }
    eprintln!("[weather] WARN: no writable data dir, using {:?}", candidates.first());
    candidates.first().cloned().unwrap_or_else(|| std::env::temp_dir())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let mut builder = tauri::Builder::default();
    #[cfg(desktop)]
    {
        builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    }
    builder
        .setup(|app| {
            let dir = pick_data_dir(app);
            let state = Arc::new(AppState::new(dir.clone()));
            app.manage(state.clone());
            state.init();
            // The window is created here (tauri.conf.json sets create:false) so the
            // WebView2 user data folder always lives next to our writable data dir.
            let wv_dir = dir.join("webview");
            let _ = std::fs::create_dir_all(&wv_dir);
            let title = format!("Погода · {}", state.current_city().name);
            let mut wb = tauri::WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title(&title)
                .inner_size(1180.0, 860.0)
                .min_inner_size(380.0, 600.0);
            if std::fs::create_dir_all(&wv_dir).is_ok() {
                wb = wb.data_directory(wv_dir);
            }
            if let Err(e) = wb.build() {
                eprintln!("[weather] window build failed: {e}");
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_weather,
            refresh_weather,
            set_city,
            search_cities,
            current_city,
            update::check_update,
            update::install_update
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

/// Headless check: fetch all sources, aggregate, print payload JSON to stdout.
pub fn selftest() {
    let dir = std::env::var("WEATHER_SELFTEST_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir().join("weather-live-selftest"));
    let cd = std::fs::create_dir_all(&dir);
    if let Some(id) = std::env::var("WEATHER_CITY").ok().and_then(|v| v.parse::<u32>().ok()) {
        let _ = std::fs::write(dir.join("config.json"), format!("{{\"city_id\": {id}}}"));
    }
    eprintln!("[selftest] dir={} create_dir_all={:?}", dir.display(), cd);
    let state = Arc::new(AppState::new(dir));
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| state.refresh()));
    let (payload, refreshing, last_error, _, _) = state.snapshot();
    eprintln!("[selftest] refresh_ok={} refreshing={} last_error={:?}", res.is_ok(), refreshing, last_error);
    match payload {
        Some(p) => {
            let ok = p.get("ok_count").and_then(|v| v.as_i64()).unwrap_or(-1);
            eprintln!("[selftest] ok_count={ok}");
            for s in p.get("sources").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
                eprintln!(
                    "  {:14} ok={} stale={} days={} err={}",
                    s.get("id").and_then(|v| v.as_str()).unwrap_or("?"),
                    s.get("ok").and_then(|v| v.as_bool()).unwrap_or(false),
                    s.get("stale").and_then(|v| v.as_bool()).unwrap_or(false),
                    s.get("days").and_then(|v| v.as_i64()).unwrap_or(0),
                    s.get("error").and_then(|v| v.as_str()).unwrap_or("-"),
                );
            }
            println!("{}", serde_json::to_string_pretty(&p).unwrap_or_default());
        }
        None => {
            eprintln!("[selftest] no payload");
            std::process::exit(2);
        }
    }
}
