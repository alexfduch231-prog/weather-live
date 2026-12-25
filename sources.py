# -*- coding: utf-8 -*-
"""Fetch and parse forecasts for a chosen Russian city from several weather sites."""
import gzip
import html
import json
import os
import re
import urllib.request
import xml.etree.ElementTree as ET
from datetime import datetime, timedelta, timezone

LAT = 56.4773
LON = 53.7978
TZ = timezone(timedelta(hours=4))
UA = ("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 "
      "(KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")

MONTHS = {
    "января": 1, "февраля": 2, "марта": 3, "апреля": 4, "мая": 5, "июня": 6,
    "июля": 7, "августа": 8, "сентября": 9, "октября": 10, "ноября": 11, "декабря": 12,
}
WEEKDAYS = {
    "понедельник": 1, "вторник": 2, "среда": 3, "четверг": 4,
    "пятница": 5, "суббота": 6, "воскресенье": 7,
    "пн": 1, "вт": 2, "ср": 3, "чт": 4, "пт": 5, "сб": 6, "вс": 7,
}


WEB_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "web")
_CITIES = None


def cities_all():
    global _CITIES
    if _CITIES is None:
        with open(os.path.join(WEB_DIR, "cities.json"), "r", encoding="utf-8") as f:
            _CITIES = json.load(f).get("cities", [])
    return _CITIES


def city_by_id(cid):
    for c in cities_all():
        if c["id"] == cid:
            return c
    return None


def default_city():
    for c in cities_all():
        if c.get("name") == "Сарапул":
            return c
    return cities_all()[0]


def is_default(city):
    return bool(city) and city["id"] == default_city()["id"]


def city_tz(city):
    return timezone(timedelta(seconds=int((city or {}).get("tz") or 14400)))


def region_full(city):
    r = (city or {}).get("region") or ""
    return (r + ", Россия") if r else "Россия"


def tz_label(tz_sec):
    tz_sec = int(tz_sec or 0)
    sign = "-" if tz_sec < 0 else "+"
    a = abs(tz_sec)
    h, m = a // 3600, (a % 3600) // 60
    return "UTC%s%d%s" % (sign, h, (":%02d" % m) if m else "")


def city_public(city):
    return {
        "id": city["id"],
        "name": city["name"],
        "region": region_full(city),
        "lat": city.get("lat"),
        "lon": city.get("lon"),
        "pop": city.get("pop", 0),
        "tz": int(city.get("tz") or 0),
        "tz_label": tz_label(city.get("tz")),
    }


def _norm(s):
    return s.lower().replace("ё", "е").replace(",", " ")


def search_cities(q, limit=50):
    nq = _norm((q or "").strip())
    if not nq:
        return cities_all()[:limit]
    scored = []
    for c in cities_all():
        n = _norm(c.get("name") or "")
        r = _norm(c.get("region") or "")
        if n == nq:
            rank = 0
        elif n.startswith(nq):
            rank = 1
        elif nq in n:
            rank = 2
        elif nq in r or r.startswith(nq):
            rank = 3
        else:
            continue
        scored.append((rank, -int(c.get("pop") or 0), c.get("name") or "", c))
    scored.sort(key=lambda x: (x[0], x[1], x[2]))
    return [x[3] for x in scored[:limit]]


def now_local(city=None):
    return datetime.now(city_tz(city) if city else TZ)


def today_local(city=None):
    return now_local(city).date()


def fetch(url, timeout=25, headers=None):
    h = {
        "User-Agent": UA,
        "Accept": "text/html,application/xhtml+xml,application/json;q=0.9,*/*;q=0.8",
        "Accept-Language": "ru-RU,ru;q=0.9,en;q=0.8",
        "Accept-Encoding": "gzip",
    }
    if headers:
        h.update(headers)
    req = urllib.request.Request(url, headers=h)
    with urllib.request.urlopen(req, timeout=timeout) as r:
        raw = r.read()
        enc = (r.headers.get("Content-Encoding") or "").lower()
        if "gzip" in enc:
            raw = gzip.decompress(raw)
        return raw.decode("utf-8", "replace")


def strip_tags(s):
    s = re.sub(r"<script[\s\S]*?</script>", " ", s, flags=re.I)
    s = re.sub(r"<style[\s\S]*?</style>", " ", s, flags=re.I)
    s = re.sub(r"<[^>]+>", " ", s)
    s = html.unescape(s)
    s = s.replace("\xa0", " ").replace("−", "-").replace("–", "-").replace("⁠", "")
    return re.sub(r"\s+", " ", s)


def mkdate(day, month_name, year_hint=None):
    month = MONTHS.get(month_name.lower())
    if not month:
        return None
    now = today_local()
    year = year_hint or now.year
    if month < now.month - 6:
        year += 1
    try:
        return datetime(year, month, int(day)).date().isoformat()
    except ValueError:
        return None


def num(v):
    try:
        return float(str(v).replace(",", "."))
    except (TypeError, ValueError):
        return None


def r1(v):
    return None if v is None else round(float(v), 1)


# ---------------------------------------------------------------- categories
def cat_from_text(text):
    t = (text or "").lower()
    if any(w in t for w in ["гроз", "thunder", "storm"]):
        return "thunder"
    if any(w in t for w in ["снег", "snow", "метел", "позем", "sleet", "снежн"]):
        if any(w in t for w in ["дожд", "rain", "grains", "зерн"]):
            return "sleet"
        return "snow"
    if any(w in t for w in ["переохл", "ледян", "freezing", "мокрый"]):
        return "sleet"
    if any(w in t for w in ["дожд", "rain", "drizzle", "морос"]):
        return "rain"
    if any(w in t for w in ["туман", "дымк", "fog", "mist"]):
        return "fog"
    if any(w in t for w in ["пасмур", "облачн", "overcast", "облачно"]):
        return "overcast"
    if any(w in t for w in ["малооблач", "перемен", "с проясн", "partly", "облачно с"]):
        return "partly"
    if any(w in t for w in ["ясно", "безоблач", "солнеч", "clear", "sunny"]):
        return "clear"
    return None


WMO = {
    0: ("clear", "Ясно"), 1: ("partly", "Малооблачно"), 2: ("partly", "Переменная облачность"),
    3: ("overcast", "Пасмурно"), 45: ("fog", "Туман"), 48: ("fog", "Туман"),
    51: ("fog", "Морось"), 53: ("fog", "Морось"), 55: ("fog", "Морось"),
    56: ("sleet", "Переохлаждённая морось"), 57: ("sleet", "Переохлаждённая морось"),
    61: ("rain", "Небольшой дождь"), 63: ("rain", "Дождь"), 65: ("rain", "Сильный дождь"),
    66: ("sleet", "Переохлаждённый дождь"), 67: ("sleet", "Переохлаждённый дождь"),
    71: ("snow", "Небольшой снег"), 73: ("snow", "Снег"), 75: ("snow", "Сильный снег"),
    77: ("snow", "Снежные зёрна"), 80: ("rain", "Ливневый дождь"), 81: ("rain", "Ливневый дождь"),
    82: ("rain", "Сильный ливень"), 85: ("snow", "Ливневый снег"), 86: ("snow", "Сильный снег"),
    95: ("thunder", "Гроза"), 96: ("thunder", "Гроза"), 99: ("thunder", "Гроза"),
}


def wmo_desc(code):
    c = WMO.get(int(code) if code is not None else -1)
    return c if c else (None, "—")


# ---------------------------------------------------------------- Open-Meteo
def src_open_meteo(city, model, label, source_id):
    url = (
        "https://api.open-meteo.com/v1/forecast?latitude=%.4f&longitude=%.4f"
        "&daily=temperature_2m_max,temperature_2m_min,precipitation_sum,"
        "precipitation_probability_max,wind_speed_10m_max,wind_direction_10m_dominant,weather_code"
        "&hourly=temperature_2m,apparent_temperature,precipitation_probability,wind_speed_10m,wind_direction_10m,weather_code"
        "&timezone=auto&forecast_days=10&models=%s" % (city["lat"], city["lon"], model)
    )
    j = json.loads(fetch(url))
    d = j.get("daily") or {}
    days = {}
    for i, date in enumerate(d.get("time") or []):
        code = d["weather_code"][i]
        cat, desc = wmo_desc(code)
        wind = num(d["wind_speed_10m_max"][i])
        wdir = num(d["wind_direction_10m_dominant"][i])
        days[date] = {
            "tmin": num(d["temperature_2m_min"][i]),
            "tmax": num(d["temperature_2m_max"][i]),
            "desc": desc,
            "cat": cat,
            "wind": None if wind is None else wind / 3.6,
            "wind_dir": deg_to_dir(wdir) if wdir is not None else None,
            "precip": num(d["precipitation_sum"][i]),
            "precip_prob": num(d["precipitation_probability_max"][i]),
        }
    h = j.get("hourly") or {}
    hourly = {}
    for i, t in enumerate(h.get("time") or []):
        code = h["weather_code"][i]
        cat, desc = wmo_desc(code)
        wind = num(h["wind_speed_10m"][i])
        wdir = num(h["wind_direction_10m"][i])
        hourly[t[:16]] = {
            "temp": num(h["temperature_2m"][i]),
            "feels": num(h["apparent_temperature"][i]),
            "prob": num(h["precipitation_probability"][i]),
            "wind": None if wind is None else wind / 3.6,
            "wind_dir": deg_to_dir(wdir) if wdir is not None else None,
            "cat": cat, "desc": desc,
        }
    return {"id": source_id, "name": label, "days": days, "hourly": hourly}


DIRS = ["С", "СВ", "В", "ЮВ", "Ю", "ЮЗ", "З", "СЗ"]


def deg_to_dir(deg):
    if deg is None:
        return None
    return DIRS[int((deg + 22.5) // 45) % 8]


GIS_DIRS = {0: None, 1: "С", 2: "СВ", 3: "В", 4: "ЮВ", 5: "Ю", 6: "ЮЗ", 7: "З", 8: "СЗ"}


# ---------------------------------------------------------------- met.no (yr.no)
SYMBOL_CAT = {
    "clearsky": ("clear", "Ясно"), "fair": ("partly", "Малооблачно"),
    "partlycloudy": ("partly", "Переменная облачность"), "cloudy": ("overcast", "Облачно"),
    "fog": ("fog", "Туман"), "lightrain": ("rain", "Небольшой дождь"), "rain": ("rain", "Дождь"),
    "heavyrain": ("rain", "Сильный дождь"), "lightrainshowers": ("rain", "Небольшой ливень"),
    "rainshowers": ("rain", "Ливень"), "heavyrainshowers": ("rain", "Сильный ливень"),
    "lightsleet": ("sleet", "Небольшой мокрый снег"), "sleet": ("sleet", "Мокрый снег"),
    "heavysleet": ("sleet", "Сильный мокрый снег"), "lightsnow": ("snow", "Небольшой снег"),
    "snow": ("snow", "Снег"), "heavysnow": ("snow", "Сильный снег"),
    "lightsnowshowers": ("snow", "Небольшой снегопад"), "snowshowers": ("snow", "Снегопад"),
    "heavysnowshowers": ("snow", "Сильный снегопад"), "thunderstorm": ("thunder", "Гроза"),
    "lightrainandthunder": ("thunder", "Гроза с дождём"), "rainandthunder": ("thunder", "Гроза с дождём"),
}


def symbol_desc(code):
    c = (code or "").split("_")[0]
    if c in SYMBOL_CAT:
        return SYMBOL_CAT[c]
    for key in sorted(SYMBOL_CAT, key=len, reverse=True):
        if c.startswith(key):
            return SYMBOL_CAT[key]
    return (None, "—")


def src_metno(city):
    url = "https://api.met.no/weatherapi/locationforecast/2.0/compact?lat=%.4f&lon=%.4f" % (city["lat"], city["lon"])
    j = json.loads(fetch(url, headers={"User-Agent": "weather-live/1.0 (personal weather board)"}))
    tz = city_tz(city)
    today = datetime.now(tz).date()
    per = {}
    hourly = {}
    current = None
    for item in j["properties"]["timeseries"]:
        t = item["time"]
        dt = datetime.fromisoformat(t.replace("Z", "+00:00")).astimezone(tz)
        date = dt.date().isoformat()
        d = item["data"]["instant"]["details"]
        temp = num(d.get("air_temperature"))
        if temp is None:
            continue
        rec = per.setdefault(date, {"temps": [], "winds": [], "precip": 0.0,
                                    "sym": [], "probs": []})
        rec["temps"].append(temp)
        w = num(d.get("wind_speed"))
        if w is not None:
            rec["winds"].append(w)
        sym = None
        prob = None
        for nr in ("next_1_hours", "next_6_hours", "next_12_hours"):
            n = item["data"].get(nr)
            if n:
                sym = n.get("summary", {}).get("symbol_code") or sym
                pa = num(n.get("details", {}).get("precipitation_amount"))
                if pa:
                    rec["precip"] += pa
                pr = n.get("details", {}).get("probability_of_precipitation")
                if pr is not None:
                    prob = pr
                    rec["probs"].append(pr)
                break
        if sym:
            rec["sym"].append(sym)
        hcat, hdesc = symbol_desc(sym) if sym else (None, "—")
        hourly[dt.strftime("%Y-%m-%dT%H:00")] = {
            "temp": temp, "wind": w, "feels": None, "prob": prob,
            "cat": hcat, "desc": hdesc, "wind_dir": None,
        }
        if current is None and dt.date() == today:
            current = {"temp": temp, "wind": w, "desc": symbol_desc(sym)[1]}
    days = {}
    for date, rec in per.items():
        temps = rec["temps"]
        if len(temps) < 4:
            continue
        syms = [s for s in rec["sym"] if s]
        cat, desc = (None, "—")
        if syms:
            # most frequent daytime-ish symbol
            from collections import Counter
            most = Counter(syms).most_common(1)[0][0]
            cat, desc = symbol_desc(most)
        days[date] = {
            "tmin": min(temps), "tmax": max(temps), "desc": desc, "cat": cat,
            "wind": max(rec["winds"]) if rec["winds"] else None,
            "wind_dir": None,
            "precip": rec["precip"],
            "precip_prob": max(rec["probs"]) if rec["probs"] else None,
        }
    return {"id": "metno", "name": "yr.no / Met.no", "days": days, "current": current, "hourly": hourly}


# ---------------------------------------------------------------- wttr.in
def _wttr_desc(obj):
    """wttr.in with lang=ru puts Russian text into lang_ru (dict or list of dicts); weatherDesc stays English."""
    def pick(key):
        v = obj.get(key)
        if isinstance(v, list):
            v = v[0] if v else {}
        return ((v or {}).get("value") or "").strip()
    return pick("lang_ru") or pick("weatherDesc")


def src_wttr(city):
    slug = "Sarapul" if is_default(city) else "%.4f,%.4f" % (city["lat"], city["lon"])
    j = json.loads(fetch("https://wttr.in/%s?format=j1&lang=ru" % slug, timeout=30))
    days = {}
    hourly = {}
    for w in j.get("weather", []):
        date = w.get("date")
        if not date:
            continue
        hrs = w.get("hourly", [])
        winds, probs, syms, temps = [], [], [], []
        for h in hrs:
            t = num(h.get("tempC"))
            if t is not None:
                temps.append(t)
            ws = num(h.get("windspeedKmph"))
            if ws is not None:
                winds.append(ws / 3.6)
            p = num(h.get("chanceofrain")) or 0
            p2 = num(h.get("chanceofsnow")) or 0
            probs.append(max(p, p2))
            d = _wttr_desc(h)
            if d:
                syms.append(d.strip())
            hh = int(str(h.get("time") or "0")) // 100
            hourly["%sT%02d:00" % (date, hh)] = {
                "temp": t, "feels": num(h.get("FeelsLikeC")), "prob": max(p, p2),
                "wind": None if ws is None else ws / 3.6,
                "wind_dir": h.get("winddir16Point"),
                "cat": cat_from_text(d), "desc": d.strip() or "—",
            }
        tmin = num(w.get("mintempC"))
        tmax = num(w.get("maxtempC"))
        if tmin is None and temps:
            tmin, tmax = min(temps), max(temps)
        from collections import Counter
        desc = Counter(syms).most_common(1)[0][0] if syms else "—"
        days[date] = {
            "tmin": tmin, "tmax": tmax, "desc": desc, "cat": cat_from_text(desc),
            "wind": max(winds) if winds else None,
            "wind_dir": hrs[0].get("winddir16Point") if hrs else None,
            "precip_prob": max(probs) if probs else None,
        }
    current = None
    cc = (j.get("current_condition") or [{}])[0]
    if cc:
        current = {
            "temp": num(cc.get("temp_C")), "feels": num(cc.get("FeelsLikeC")),
            "desc": _wttr_desc(cc) or None,
            "wind": num(cc.get("windspeedKmph")) / 3.6 if num(cc.get("windspeedKmph")) is not None else None,
            "wind_dir": cc.get("winddir16Point"),
            "humidity": num(cc.get("humidity")),
            "pressure": round(num(cc.get("pressure")) * 0.75006) if num(cc.get("pressure")) else None,
        }
    return {"id": "wttr", "name": "WorldWeatherOnline (wttr.in)", "days": days, "current": current, "hourly": hourly}


# ---------------------------------------------------------------- Gismeteo
def src_gismeteo():
    url = "https://services.gismeteo.ru/inform-service/inf_chrome/forecast/?city=4510&lang=ru"
    root = ET.fromstring(fetch(url))
    days = {}
    hourly = {}
    for day in root.findall(".//day"):
        date = day.get("date")
        tmin, tmax = num(day.get("tmin")), num(day.get("tmax"))
        for fc in day.findall("forecast"):
            valid = fc.get("valid") or ""
            v = fc.find("values")
            if not valid or v is None:
                continue
            dsc = v.get("descr") or "—"
            hourly[valid[:16]] = {
                "temp": num(v.get("t")), "feels": num(v.get("hi")),
                "prob": None, "wind": num(v.get("ws")),
                "wind_dir": GIS_DIRS.get(int(v.get("wd") or 0)),
                "cat": cat_from_text(dsc), "desc": dsc,
            }
        if not date or tmin is None or tmax is None:
            continue
        desc = day.get("descr") or "—"
        days[date] = {
            "tmin": tmin, "tmax": tmax, "desc": desc, "cat": cat_from_text(desc),
            "wind": num(day.get("ws")), "wind_dir": GIS_DIRS.get(int(day.get("wd") or 0)),
            "precip": num(day.get("prflt")),
        }
    current = None
    fact = root.find(".//fact")
    if fact is not None:
        v = fact.find("values")
        if v is not None:
            current = {
                "temp": num(v.get("t")), "feels": num(v.get("hi")),
                "desc": v.get("descr"), "wind": num(v.get("ws")),
                "wind_dir": GIS_DIRS.get(int(v.get("wd") or 0)),
                "humidity": num(v.get("hum")), "pressure": num(v.get("p")),
                "observed": fact.get("valid"),
            }
    return {"id": "gismeteo", "name": "Gismeteo", "days": days, "current": current, "hourly": hourly}


# ---------------------------------------------------------------- world-weather.ru
WW_DAYS = ("Понедельник", "Вторник", "Среда", "Четверг", "Пятница", "Суббота", "Воскресенье")
WW_RE = re.compile(
    r"(Понедельник|Вторник|Среда|Четверг|Пятница|Суббота|Воскресенье)\s*,\s*(\d{1,2})\s+"
    r"(января|февраля|марта|апреля|мая|июня|июля|августа|сентября|октября|ноября|декабря)\s+"
    r"((?:(?!" + "|".join(WW_DAYS) + r").){0,900})",
    re.S,
)
WW_SLOT = re.compile(r"(?:Ночь|Утро|День|Вечер)\s+(-?\d+)°\s+(-?\d+)°\s+(\d+)%\s+(\d+)\s+([\d.]+)\s+(\d+)%")


def src_worldweather():
    t = strip_tags(fetch("https://world-weather.ru/pogoda/russia/sarapul/"))
    days = {}
    for m in WW_RE.finditer(t):
        date = mkdate(m.group(2), m.group(3))
        if not date:
            continue
        body = m.group(4)
        slots = WW_SLOT.findall(body)
        if not slots:
            continue
        temps = [int(s[0]) for s in slots]
        probs = [int(s[2]) for s in slots]
        winds = [float(s[4]) for s in slots]
        days[date] = {
            "tmin": min(temps), "tmax": max(temps),
            "desc": "—" if max(probs) < 30 else "Осадки возможны",
            "cat": "snow" if max(probs) >= 60 else None,
            "wind": max(winds), "wind_dir": None, "precip_prob": max(probs),
        }
    if not days:
        raise ValueError("world-weather: no day blocks parsed")
    return {"id": "worldweather", "name": "World-Weather.ru", "days": days}
MAIL_RE = re.compile(
    r"(Пн|Вт|Ср|Чт|Пт|Сб|Вс)\s+(\d{1,2})\s+(января|февраля|марта|апреля|мая|июня|июля|августа|сентября|октября|ноября|декабря)\s+"
    r"(-?\d+)\s*°\s+(-?\d+)\s*°\s*"
    r"([а-яёa-z][а-яёa-z ,\-]{0,40}?)?(?=\s+(?:Пн|Вт|Ср|Чт|Пт|Сб|Вс)\s+\d{1,2}\s|Прогноз|$)",
    re.I,
)


def src_mailru():
    t = strip_tags(fetch("https://pogoda.mail.ru/prognoz/sarapul/"))
    days = {}
    for m in MAIL_RE.finditer(t):
        date = mkdate(m.group(2), m.group(3))
        if not date:
            continue
        desc = (m.group(6) or "—").strip(" ,")
        days[date] = {
            "tmin": int(m.group(5)), "tmax": int(m.group(4)), "desc": desc,
            "cat": cat_from_text(desc), "wind": None, "wind_dir": None,
        }
    if not days:
        raise ValueError("mail.ru: no days parsed")
    return {"id": "mailru", "name": "Mail.ru Погода", "days": days}


# ---------------------------------------------------------------- RP5
def src_rp5():
    url = "https://rp5.ru/%D0%9F%D0%BE%D0%B3%D0%BE%D0%B4%D0%B0_%D0%B2_%D0%A1%D0%B0%D1%80%D0%B0%D0%BF%D1%83%D0%BB%D0%B5"
    h = fetch(url)
    i = h.find('id="forecastTable"')
    if i < 0:
        raise ValueError("rp5: forecastTable not found")
    seg = h[i:i + 300000]
    m = re.search(r'<tr class="forecastDate">(.*?)</tr>', seg, re.S)
    if not m:
        raise ValueError("rp5: date row not found")
    date_cells = re.findall(r'colspan="(\d+)"[\s\S]*?<span class="weekDay"><b>([^<]+)</b></span>', m.group(1))
    dates = []
    today = today_local()
    unknown = 0
    prev = None
    for colspan, label in date_cells:
        dm = re.search(r'(\d{1,2})\s+(января|февраля|марта|апреля|мая|июня|июля|августа|сентября|октября|ноября|декабря)', label.lower())
        if dm:
            d = mkdate(dm.group(1), dm.group(2))
        elif "сегодня" in label.lower():
            d = today.isoformat()
        elif "завтра" in label.lower():
            d = (today + timedelta(days=1)).isoformat()
        elif prev:
            d = (datetime.fromisoformat(prev).date() + timedelta(days=1)).isoformat()
        else:
            unknown += 1
            d = (today + timedelta(days=unknown)).isoformat()
        dates.append(d)
        prev = d
    tm = re.search(r'<tr class="forecastTime">(.*?)</tr>', seg, re.S)
    hours = []
    if tm:
        hours = [int(x) for x in re.findall(r'<td class="(?:n|n2|d2)[^"]*">\s*(\d{1,2})\s*</td>', tm.group(1))]
    ti = seg.find('class="t_temperature"')
    if ti < 0:
        raise ValueError("rp5: temperature row not found")
    tstart = seg.rfind("<tr", 0, ti)
    tend = seg.find("</tr>", ti)
    row = seg[tstart:tend]
    temps = [int(x) for x in re.findall(r'class="t_0"><b>(-?\d+)</b>', row)]
    if not temps:
        raise ValueError("rp5: no temperatures parsed")
    n = min(len(temps), len(hours))
    if n < 4:
        raise ValueError("rp5: too few slots (%d)" % n)
    # assign calendar dates by hour wrap
    per = {}
    hourly = {}
    date = today
    prev_hour = None
    for k in range(n):
        hr = hours[k]
        if prev_hour is not None and hr <= prev_hour:
            date += timedelta(days=1)
        prev_hour = hr
        per.setdefault(date.isoformat(), []).append(temps[k])
        hourly["%sT%02d:00" % (date.isoformat(), hr)] = {
            "temp": temps[k], "feels": None, "prob": None, "wind": None, "wind_dir": None,
            "cat": None, "desc": "—",
        }
    days = {}
    for diso, vals in per.items():
        if len(vals) < 2:
            continue
        days[diso] = {"tmin": min(vals), "tmax": max(vals), "desc": "—", "cat": None,
                      "wind": None, "wind_dir": None}
    if not days:
        raise ValueError("rp5: no days built")
    return {"id": "rp5", "name": "РП5 (rp5.ru)", "days": days, "hourly": hourly}


# ---------------------------------------------------------------- registry
def source_list(city=None):
    """Sources available for this city: Sarapul gets the extended nine-source set, others five."""
    city = city or default_city()
    lst = []
    if is_default(city):
        lst += [
            ("gismeteo", lambda: src_gismeteo()),
            ("rp5", lambda: src_rp5()),
            ("worldweather", lambda: src_worldweather()),
            ("mailru", lambda: src_mailru()),
        ]
    lst += [
        ("wttr", lambda: src_wttr(city)),
        ("metno", lambda: src_metno(city)),
        ("om_icon", lambda: src_open_meteo(city, "icon_seamless", "Open-Meteo ICON", "om_icon")),
        ("om_ecmwf", lambda: src_open_meteo(city, "ecmwf_ifs025", "Open-Meteo ECMWF", "om_ecmwf")),
        ("om_gfs", lambda: src_open_meteo(city, "gfs_seamless", "Open-Meteo GFS", "om_gfs")),
    ]
    return lst


def fetch_all(city=None):
    """Run all fetchers for the city concurrently. Returns {id: result-or-error}."""
    from concurrent.futures import ThreadPoolExecutor
    city = city or default_city()
    jobs = source_list(city)
    out = {}

    def run(item):
        sid, fn = item
        try:
            res = fn()
            res["ok"] = True
            res["error"] = None
            return sid, res
        except Exception as e:  # noqa: BLE001
            return sid, {"id": sid, "ok": False, "error": "%s: %s" % (type(e).__name__, str(e)[:200])}

    with ThreadPoolExecutor(max_workers=len(jobs)) as ex:
        for sid, res in ex.map(run, jobs):
            out[sid] = res
    return out
