#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if std::env::var("WEATHER_SELFTEST").map(|v| !v.is_empty()).unwrap_or(false) {
        weather_live_lib::selftest();
        return;
    }
    weather_live_lib::run();
}
