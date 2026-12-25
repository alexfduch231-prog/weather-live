# -*- coding: utf-8 -*-
"""Consensus aggregation of forecasts from multiple sources."""
import statistics as st
from datetime import datetime, timedelta
from datetime import time as dtime
import sources

WD_RU = ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"]
WD_FULL = ["Понедельник", "Вторник", "Среда", "Четверг", "Пятница", "Суббота", "Воскресенье"]
MONTH_RU = ["января", "февраля", "марта", "апреля", "мая", "июня",
            "июля", "августа", "сентября", "октября", "ноября", "декабря"]

CAT_LABEL = {
    "clear": "Ясно", "partly": "Малооблачно", "overcast": "Облачно",
    "snow": "Снег", "sleet": "Мокрый снег", "rain": "Дождь",
    "fog": "Туман", "thunder": "Гроза",
}
CAT_ORDER = ["thunder", "snow", "sleet", "rain", "fog", "overcast", "partly", "clear"]

DIR_MAP = {
    "N": "С", "NNE": "С", "NE": "СВ", "ENE": "СВ", "E": "В", "ESE": "В",
    "SE": "ЮВ", "SSE": "ЮВ", "S": "Ю", "SSW": "Ю", "SW": "ЮЗ", "WSW": "ЮЗ",
    "W": "З", "WNW": "З", "NW": "СЗ", "NNW": "СЗ",
    "С": "С", "СВ": "СВ", "В": "В", "ЮВ": "ЮВ", "Ю": "Ю", "ЮЗ": "ЮЗ", "З": "З", "СЗ": "СЗ",
}


def dir_ru(d):
    if not d:
        return None
    d = str(d).upper().strip().replace("°", "")
    if d in DIR_MAP:
        return DIR_MAP[d]
    return d[:2] if any(ch in "СВЮЗ" for ch in d) else None


def trimmed_mean(vals, tol_min=2.5):
    vals = [v for v in vals if v is not None]
    if not vals:
        return None, 0
    if len(vals) <= 2:
        return sum(vals) / len(vals), len(vals)
    med = st.median(vals)
    mad = st.median([abs(v - med) for v in vals]) or 0
    tol = max(tol_min, 2.5 * 1.4826 * mad)
    kept = [v for v in vals if abs(v - med) <= tol]
    if not kept:
        kept = [med]
    return sum(kept) / len(kept), len(kept)


def wind_chill(t, v):
    if t is None or v is None:
        return None
    if t > 10 or v < 1.3:
        return t
    try:
        return round(13.12 + 0.6215 * t - 11.37 * (v ** 0.16) + 0.3965 * t * (v ** 0.16))
    except Exception:
        return t


def consensus_cat(votes):
    votes = [v for v in votes if v]
    if not votes:
        return None
    counts = {}
    for v in votes:
        counts[v] = counts.get(v, 0) + 1
    best = sorted(counts.items(), key=lambda kv: (-kv[1], CAT_ORDER.index(kv[0]) if kv[0] in CAT_ORDER else 99))
    return best[0][0]


def aggregate(merged, days_ahead=8, city=None):
    city = city or sources.default_city()
    tz = sources.city_tz(city)
    generated = datetime.now(tz)
    today = generated.date()
    day_sources = {}
    for sid, r in merged.items():
        if not r.get("ok"):
            continue
        name = r.get("name") or sid
        for date, d in (r.get("days") or {}).items():
            day_sources.setdefault(date, []).append({
                "id": sid, "name": name, "tmin": d.get("tmin"), "tmax": d.get("tmax"),
                "desc": d.get("desc"), "cat": d.get("cat"), "wind": d.get("wind"),
                "wind_dir": d.get("wind_dir"), "precip_prob": d.get("precip_prob"),
                "stale": bool(r.get("stale")),
            })

    days = []
    for i in range(days_ahead):
        d = today + timedelta(days=i)
        iso = d.isoformat()
        rows = day_sources.get(iso, [])
        mins = [x["tmin"] for x in rows if x["tmin"] is not None]
        maxs = [x["tmax"] for x in rows if x["tmax"] is not None]
        cmin, nmin = trimmed_mean(mins)
        cmax, nmax = trimmed_mean(maxs)
        if cmin is not None and cmax is not None and cmin > cmax:
            cmin, cmax = cmax, cmin
        cats = [x["cat"] for x in rows if x["cat"]]
        cat = consensus_cat(cats)
        winds = [x["wind"] for x in rows if x["wind"] is not None]
        wdirs = [dir_ru(x["wind_dir"]) for x in rows if x["wind_dir"]]
        wdir = None
        if wdirs:
            counts = {}
            for w in wdirs:
                counts[w] = counts.get(w, 0) + 1
            wdir = sorted(counts.items(), key=lambda kv: -kv[1])[0][0]
        probs = [x["precip_prob"] for x in rows if x["precip_prob"] is not None]
        wind_avg = round(st.median(winds), 1) if winds else None
        agree = 0
        if mins and maxs and cmin is not None and cmax is not None:
            close = sum(1 for x in rows if x["tmin"] is not None and x["tmax"] is not None
                        and abs(x["tmin"] - cmin) <= 2.5 and abs(x["tmax"] - cmax) <= 2.5)
            agree = round(100 * close / len(rows))
        spread = round(st.pstdev(mins), 1) if len(mins) > 1 else 0.0
        days.append({
            "date": iso,
            "weekday": WD_RU[d.weekday()],
            "weekday_full": WD_FULL[d.weekday()],
            "day": d.day,
            "month": MONTH_RU[d.month - 1],
            "is_today": i == 0,
            "is_tomorrow": i == 1,
            "tmin": None if cmin is None else round(cmin),
            "tmax": None if cmax is None else round(cmax),
            "tmin_exact": None if cmin is None else round(cmin, 1),
            "tmax_exact": None if cmax is None else round(cmax, 1),
            "cat": cat,
            "desc": CAT_LABEL.get(cat, "—") if cat else "—",
            "wind": wind_avg,
            "wind_dir": wdir,
            "precip_prob": None if not probs else round(st.median(probs)),
            "confidence": agree,
            "spread": spread,
            "n_sources": len(rows),
            "feels_min": wind_chill(cmin, wind_avg),
            "feels_max": wind_chill(cmax, wind_avg),
            "sources": sorted(rows, key=lambda x: -len(x["name"])),
        })

    # ---- current conditions
    cur_candidates = []
    for sid, r in merged.items():
        c = (r or {}).get("current")
        if c and c.get("temp") is not None:
            cur_candidates.append((sid, r.get("name") or sid, c))
    cur_temp = None
    cur_feels = None
    cur_desc = None
    cur_cat = None
    cur_wind = None
    cur_dir = None
    cur_hum = None
    cur_press = None
    cur_obs = None
    cur_source = None
    if cur_candidates:
        temps = [c["temp"] for _, _, c in cur_candidates]
        cur_temp = round(st.median(temps))
        # prefer gismeteo / structured russian source for the description
        pref = sorted(cur_candidates, key=lambda x: 0 if x[0] == "gismeteo" else (1 if x[0] == "wttr" else 2))
        for sid, name, c in pref:
            if cur_desc is None and c.get("desc"):
                cur_desc = str(c["desc"]).strip()
                cur_cat = sources.cat_from_text(cur_desc)
                cur_source = name
            if cur_feels is None and c.get("feels") is not None:
                cur_feels = c["feels"]
            if cur_wind is None and c.get("wind") is not None:
                cur_wind = round(c["wind"], 1)
            if cur_dir is None and c.get("wind_dir"):
                cur_dir = dir_ru(c["wind_dir"])
            if cur_hum is None and c.get("humidity") is not None:
                cur_hum = round(c["humidity"])
            if cur_press is None and c.get("pressure") is not None:
                cur_press = round(c["pressure"])
            if cur_obs is None and c.get("observed"):
                cur_obs = str(c["observed"])[11:16]
        if cur_wind is None:
            cur_wind = round(st.median([c["wind"] for _, _, c in cur_candidates if c.get("wind") is not None]), 1) \
                if any(c.get("wind") is not None for _, _, c in cur_candidates) else None
        if cur_feels is None:
            cur_feels = wind_chill(cur_temp, cur_wind)
        if not cur_desc:
            cur_desc = "—"

    # ---- hourly consensus
    hour_sources = {}
    for sid, r in merged.items():
        if not r.get("ok"):
            continue
        name = r.get("name") or sid
        for key, h in (r.get("hourly") or {}).items():
            hour_sources.setdefault(key, []).append({
                "id": sid, "name": name,
                "temp": h.get("temp"), "feels": h.get("feels"), "cat": h.get("cat"),
                "desc": h.get("desc"), "prob": h.get("prob"), "wind": h.get("wind"),
                "wind_dir": h.get("wind_dir"),
            })
    hourly = []
    start = generated.replace(minute=0, second=0, microsecond=0)
    horizon_end = datetime.combine(today + timedelta(days=days_ahead - 1), dtime(23, 0), tzinfo=tz)
    k = 0
    while True:
        t = start + timedelta(hours=k)
        k += 1
        if t > horizon_end:
            break
        key = t.strftime("%Y-%m-%dT%H:00")
        rows = hour_sources.get(key, [])
        temps = [x["temp"] for x in rows if x["temp"] is not None]
        if not temps:
            continue
        ctemp, n = trimmed_mean(temps, tol_min=2.0)
        winds = [x["wind"] for x in rows if x["wind"] is not None]
        cwind = round(st.median(winds), 1) if winds else None
        feels_vals = [x["feels"] for x in rows if x["feels"] is not None]
        cfeels = round(st.median(feels_vals)) if feels_vals else wind_chill(round(ctemp, 1), cwind)
        cats = [x["cat"] for x in rows if x.get("cat")]
        cat = consensus_cat(cats)
        wdirs = [dir_ru(x["wind_dir"]) for x in rows if x.get("wind_dir")]
        wdir = None
        if wdirs:
            cnt = {}
            for w in wdirs:
                cnt[w] = cnt.get(w, 0) + 1
            wdir = sorted(cnt.items(), key=lambda kv: -kv[1])[0][0]
        probs = [x["prob"] for x in rows if x.get("prob") is not None]
        hourly.append({
            "key": key, "ts": int(t.timestamp()), "time": t.strftime("%H:%M"),
            "hour": t.hour, "date": t.date().isoformat(), "day": t.day,
            "month": MONTH_RU[t.month - 1], "weekday": WD_RU[t.weekday()],
            "is_today": t.date() == today,
            "is_tomorrow": t.date() == today + timedelta(days=1),
            "day_index": (t.date() - today).days,
            "temp": round(ctemp, 1), "temp_int": round(ctemp),
            "feels": cfeels, "cat": cat, "desc": CAT_LABEL.get(cat, "—") if cat else "—",
            "wind": cwind, "wind_dir": wdir,
            "precip_prob": round(st.median(probs)) if probs else None,
            "n": n, "spread": round(st.pstdev(temps), 1) if len(temps) > 1 else 0.0,
        })

    src_status = []
    for sid, r in merged.items():
        src_status.append({
            "id": sid, "name": (r or {}).get("name") or sid,
            "ok": bool(r and r.get("ok")),
            "stale": bool(r and r.get("stale")),
            "days": len((r or {}).get("days") or {}),
            "error": (r or {}).get("error"),
            "updated": (r or {}).get("updated"),
        })

    payload = {
        "city_id": city["id"],
        "city": city["name"],
        "region": sources.region_full(city),
        "lat": city["lat"], "lon": city["lon"],
        "tz_offset": int(city.get("tz") or 0),
        "timezone": sources.tz_label(city.get("tz")),
        "generated_at": generated.isoformat(timespec="seconds"),
        "generated_ts": int(generated.timestamp()),
        "current": {
            "temp": cur_temp, "feels": cur_feels, "desc": cur_desc, "cat": cur_cat,
            "wind": cur_wind, "wind_dir": cur_dir, "humidity": cur_hum, "pressure": cur_press,
            "observed": cur_obs, "source": cur_source, "samples": len(cur_candidates),
        },
        "days": days,
        "hourly": hourly,
        "sources": src_status,
        "sources_ok": sum(1 for s in src_status if s["ok"]),
        "sources_total": len(src_status),
    }
    return payload
