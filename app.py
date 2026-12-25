# -*- coding: utf-8 -*-
"""Weather-live: consensus forecast server for Russian cities (stdlib only)."""
import json
import os
import re
import sys
import threading
import time
import traceback
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlsplit

BASE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, BASE)
import aggregate  # noqa: E402
import sources  # noqa: E402

DATA_DIR = os.path.join(BASE, "data")
WEB_DIR = os.path.join(BASE, "web")
LATEST = os.path.join(DATA_DIR, "latest.json")
SRC_CACHE = os.path.join(DATA_DIR, "sources.json")
CONFIG = os.path.join(DATA_DIR, "config.json")
REFRESH_SEC = int(os.environ.get("WEATHER_REFRESH_SEC", "900"))
STALE_MAX = 6 * 3600
PORT = int(os.environ.get("WEATHER_PORT", "8791"))

state = {
    "lock": threading.Lock(),
    "meta_lock": threading.Lock(),
    "city_id": sources.default_city()["id"],
    "payload": None,
    "refreshing": False,
    "pending": False,
    "last_ok_ts": 0,
    "last_error": None,
    "next_refresh_ts": 0,
}


def log(*a):
    print("[weather]", *a, flush=True)


def ensure_dirs():
    os.makedirs(DATA_DIR, exist_ok=True)


def load_json(path):
    try:
        with open(path, "r", encoding="utf-8") as f:
            return json.load(f)
    except Exception:
        return None


def save_json(path, obj):
    tmp = path + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(obj, f, ensure_ascii=False)
    os.replace(tmp, path)


def current_city():
    return sources.city_by_id(state["city_id"]) or sources.default_city()


def cache_paths(city_id):
    return (os.path.join(DATA_DIR, "latest_%d.json" % city_id),
            os.path.join(DATA_DIR, "sources_%d.json" % city_id))


def load_cache(city_id):
    latest_p, _ = cache_paths(city_id)
    paths = [latest_p]
    if city_id == sources.default_city()["id"]:
        paths.append(LATEST)
    city = sources.city_by_id(city_id) or sources.default_city()
    allowed = set(sid for sid, _ in sources.source_list(city))
    for p in paths:
        v = load_json(p)
        if not (v and v.get("days")):
            continue
        # Caches written by an older build may contain sources we no longer use (e.g. Sinoptik):
        # ignore such a cache so the payload is rebuilt from the current source set.
        ids = [s.get("id") for s in (v.get("sources") or []) if isinstance(s, dict)]
        if any(sid and sid not in allowed for sid in ids):
            continue
        return v
    return None


def start_refresh_bg():
    """Kick a background refresh; if one is already running, remember to redo it after."""
    if state["refreshing"]:
        state["pending"] = True
        return False
    threading.Thread(target=refresh, daemon=True).start()
    return True


def set_city(cid):
    city = sources.city_by_id(cid)
    if not city:
        return None
    with state["meta_lock"]:
        if state["city_id"] != cid:
            state["city_id"] = cid
            state["payload"] = None
            state["last_error"] = None
            state["next_refresh_ts"] = 0
            state["pending"] = True
    save_json(CONFIG, {"city_id": cid})
    cached = load_cache(cid)
    if cached and (time.time() - float(cached.get("generated_ts") or 0)) < REFRESH_SEC:
        with state["meta_lock"]:
            if state["city_id"] == cid and state["payload"] is None:
                state["payload"] = cached
                state["next_refresh_ts"] = int(cached["generated_ts"]) + REFRESH_SEC
    start_refresh_bg()
    return city


def refresh():
    if not state["lock"].acquire(blocking=False):
        state["pending"] = True
        return False
    try:
        state["refreshing"] = True
        state["pending"] = False
        city_id = state["city_id"]
        city = current_city()
        log("refresh started:", city["name"])
        raw = sources.fetch_all(city)
        _, src_path = cache_paths(city_id)
        prev = load_json(src_path) or {}
        if not prev and city_id == sources.default_city()["id"]:
            prev = load_json(SRC_CACHE) or {}
        now = time.time()
        merged = {}
        cache_out = {}
        for sid, r in raw.items():
            old = prev.get(sid) or {}
            ok = bool(r.get("ok")) and bool(r.get("days"))
            if ok:
                r["stale"] = False
                r["updated"] = time.strftime("%Y-%m-%dT%H:%M:%S", time.gmtime(now))
                merged[sid] = r
                cache_out[sid] = {**r, "ts": now}
            else:
                if old.get("days") and (now - float(old.get("ts") or 0)) < STALE_MAX:
                    kept = dict(old)
                    kept["ok"] = True
                    kept["stale"] = True
                    kept["error"] = r.get("error")
                    merged[sid] = kept
                    cache_out[sid] = old
                    log("source", sid, "failed, using cache:", r.get("error"))
                else:
                    merged[sid] = {"id": sid, "name": r.get("name") or sid,
                                   "ok": False, "error": r.get("error")}
                    log("source", sid, "failed:", r.get("error"))
        save_json(src_path, cache_out)
        payload = aggregate.aggregate(merged, 8, city)
        payload["refresh_sec"] = REFRESH_SEC
        payload["next_refresh_ts"] = int(now) + REFRESH_SEC
        with state["meta_lock"]:
            if state["city_id"] == city_id:
                state["payload"] = payload
                state["last_ok_ts"] = now
                state["last_error"] = None
                state["next_refresh_ts"] = int(now) + REFRESH_SEC
            else:
                log("refresh of", city["name"], "finished after city switch, discarded")
        save_json(cache_paths(city_id)[0], payload)
        ok_names = [s["id"] for s in payload["sources"] if s["ok"] and not s["stale"]]
        log("refresh done: %s (id %d) %d/%d sources, %d days" % (city["name"], city_id,
                                                                   len(ok_names), payload["sources_total"], len(payload["days"])))
        return True
    except Exception as e:  # noqa: BLE001
        with state["meta_lock"]:
            state["last_error"] = "%s: %s" % (type(e).__name__, e)
        log("refresh error:", state["last_error"])
        traceback.print_exc()
        return False
    finally:
        state["refreshing"] = False
        state["lock"].release()
        if state.get("pending"):
            state["pending"] = False
            threading.Thread(target=refresh, daemon=True).start()


def refresh_loop():
    while True:
        time.sleep(REFRESH_SEC)
        refresh()


class Handler(BaseHTTPRequestHandler):
    server_version = "WeatherLive/2.0"

    def log_message(self, fmt, *args):
        pass

    def _send(self, code, body, ctype, extra=None):
        if isinstance(body, str):
            body = body.encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.send_header("Access-Control-Allow-Origin", "*")
        if extra:
            for k, v in extra.items():
                self.send_header(k, v)
        self.end_headers()
        try:
            self.wfile.write(body)
        except (BrokenPipeError, ConnectionAbortedError, ConnectionResetError):
            pass

    def _json(self, code, obj):
        self._send(code, json.dumps(obj, ensure_ascii=False), "application/json; charset=utf-8")

    def do_OPTIONS(self):
        self._send(204, b"", "text/plain")

    def do_GET(self):
        parts = urlsplit(self.path)
        path = parts.path
        try:
            if path in ("/", "/index.html"):
                self._static("index.html")
            elif path == "/api/weather":
                payload = state["payload"]
                if payload is None:
                    c = current_city()
                    self._json(503, {"error": "warming up", "refreshing": state["refreshing"],
                                     "last_error": state["last_error"],
                                     "city_id": c["id"], "city": c["name"],
                                     "region": sources.region_full(c),
                                     "timezone": sources.tz_label(c.get("tz")),
                                     "tz_offset": int(c.get("tz") or 0)})
                    return
                out = dict(payload)
                out["refreshing"] = state["refreshing"]
                out["last_error"] = state["last_error"]
                out["server_ts"] = int(time.time())
                self._json(200, out)
            elif path == "/api/cities":
                q = (parse_qs(parts.query).get("q") or [""])[0]
                try:
                    limit = int((parse_qs(parts.query).get("limit") or ["60"])[0])
                except ValueError:
                    limit = 60
                limit = max(1, min(200, limit))
                found = sources.search_cities(q, limit)
                self._json(200, {"count": len(found), "total": len(sources.cities_all()),
                                 "cities": [sources.city_public(c) for c in found]})
            elif path == "/api/refresh":
                start_refresh_bg()
                self._json(202, {"ok": True, "started": True})
            elif path == "/favicon.ico":
                self._send(204, b"", "image/x-icon")
            elif path.startswith("/web/"):
                self._static(os.path.basename(path))
            else:
                self._send(404, "not found", "text/plain; charset=utf-8")
        except Exception as e:  # noqa: BLE001
            log("handler error:", e)
            self._json(500, {"error": str(e)})

    def do_POST(self):
        path = urlsplit(self.path).path
        try:
            if path == "/api/refresh":
                start_refresh_bg()
                self._json(202, {"ok": True, "started": True})
                return
            if path == "/api/city":
                try:
                    n = int(self.headers.get("Content-Length") or 0)
                    body = json.loads(self.rfile.read(n).decode("utf-8") or "{}")
                    cid = int(body.get("id"))
                except Exception:
                    self._json(400, {"ok": False, "error": "bad request"})
                    return
                c = set_city(cid)
                if c is None:
                    self._json(404, {"ok": False, "error": "unknown city"})
                    return
                self._json(200, {"ok": True, "city": sources.city_public(c)})
                return
            self._send(404, "not found", "text/plain; charset=utf-8")
        except Exception as e:  # noqa: BLE001
            log("handler error:", e)
            self._json(500, {"error": str(e)})

    def _static(self, name):
        safe = os.path.basename(name) or "index.html"
        full = os.path.join(WEB_DIR, safe)
        if not os.path.isfile(full):
            self._send(404, "not found", "text/plain; charset=utf-8")
            return
        ext = os.path.splitext(safe)[1].lower()
        ctype = {
            ".html": "text/html; charset=utf-8",
            ".js": "application/javascript; charset=utf-8",
            ".css": "text/css; charset=utf-8",
            ".svg": "image/svg+xml",
            ".png": "image/png",
            ".json": "application/json; charset=utf-8",
        }.get(ext, "application/octet-stream")
        with open(full, "rb") as f:
            self._send(200, f.read(), ctype)


def main():
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    ensure_dirs()
    cfg = load_json(CONFIG) or {}
    cid = cfg.get("city_id")
    if isinstance(cid, int) and sources.city_by_id(cid):
        state["city_id"] = cid
    city_id = state["city_id"]
    cached = load_cache(city_id)
    now = time.time()
    if cached and cached.get("generated_ts") and (now - cached["generated_ts"]) < REFRESH_SEC:
        state["payload"] = cached
        state["next_refresh_ts"] = int(cached.get("generated_ts", now)) + REFRESH_SEC
        log("loaded fresh cache for", cached.get("city"), "from", cached.get("generated_at"))
    else:
        log("initial refresh for", current_city()["name"], "...")
        refresh()
    t = threading.Thread(target=refresh_loop, daemon=True)
    t.start()
    srv = ThreadingHTTPServer(("127.0.0.1", PORT), Handler)
    log("http://127.0.0.1:%d/  (ctrl+c to stop)" % PORT)
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        log("stopping")
        srv.shutdown()


if __name__ == "__main__":
    main()