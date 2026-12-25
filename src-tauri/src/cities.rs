//! Dataset of Russian cities (web/cities.json) and the search used by the city picker.
use chrono::FixedOffset;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct City {
    pub id: u32,
    pub name: String,
    pub region: String,
    pub lat: f64,
    pub lon: f64,
    pub pop: u32,
    /// UTC offset in seconds (e.g. 14400 for UTC+4).
    pub tz: i32,
}

impl City {
    pub fn tz_fixed(&self) -> FixedOffset {
        FixedOffset::east_opt(self.tz).unwrap_or_else(|| FixedOffset::east_opt(3 * 3600).unwrap())
    }
    pub fn tz_label(&self) -> String {
        let sign = if self.tz < 0 { "-" } else { "+" };
        let a = self.tz.abs();
        let h = a / 3600;
        let m = (a % 3600) / 60;
        if m == 0 { format!("UTC{sign}{h}") } else { format!("UTC{sign}{h}:{m:02}") }
    }
    /// Region title for display, e.g. "Удмуртская, Россия".
    pub fn region_full(&self) -> String {
        if self.region.is_empty() { "Россия".to_string() } else { format!("{}, Россия", self.region) }
    }
}

#[derive(Deserialize)]
struct Data {
    cities: Vec<City>,
}

static CITIES: OnceLock<Vec<City>> = OnceLock::new();

pub fn all() -> &'static [City] {
    CITIES.get_or_init(|| {
        serde_json::from_str::<Data>(include_str!("../../web/cities.json"))
            .map(|d| d.cities)
            .unwrap_or_default()
    })
}

pub fn find(id: u32) -> Option<&'static City> {
    all().iter().find(|c| c.id == id)
}

/// Default city (Сарапул, Удмуртская) — the one with the extended source set.
pub fn default_city() -> &'static City {
    all().iter()
        .find(|c| c.name == "Сарапул")
        .or_else(|| all().first())
        .expect("cities.json is empty")
}

pub fn is_default(c: &City) -> bool {
    c.id == default_city().id
}

fn norm(s: &str) -> String {
    s.to_lowercase().replace('ё', "е").replace(",", " ")
}

/// Ranked substring search: name prefix, name contains, region contains. Ties by population.
pub fn search(q: &str, limit: usize) -> Vec<&'static City> {
    let nq = norm(q.trim());
    if nq.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(u8, &City)> = Vec::new();
    for c in all() {
        let name = norm(&c.name);
        let reg = norm(&c.region);
        let rank = if name == nq {
            0
        } else if name.starts_with(&nq) {
            1
        } else if name.contains(&nq) {
            2
        } else if reg.starts_with(&nq) || reg.contains(&nq) {
            3
        } else {
            continue;
        };
        scored.push((rank, c));
    }
    scored.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.pop.cmp(&a.1.pop)).then(a.1.name.cmp(&b.1.name)));
    scored.into_iter().take(limit).map(|(_, c)| c).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dataset_loads() {
        assert!(all().len() > 1000, "cities: {}", all().len());
        let d = default_city();
        assert_eq!(d.name, "Сарапул");
        assert_eq!(d.tz, 14400);
        assert_eq!(find(d.id).unwrap().name, "Сарапул");
        let hits = search("Каз", 10);
        assert!(hits.iter().any(|c| c.name == "Казань"));
        assert!(hits[0].name.starts_with("Каз"));
        let hits = search("сарапул", 10);
        assert_eq!(hits[0].name, "Сарапул");
        assert_eq!(d.tz_label(), "UTC+4");
    }
}