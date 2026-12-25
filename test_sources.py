# -*- coding: utf-8 -*-
import sys, json
sys.stdout.reconfigure(encoding="utf-8", errors="replace")
import sources
res = sources.fetch_all()
for sid, r in res.items():
    if not r.get("ok"):
        print("FAIL", sid, r.get("error")); continue
    h = r.get("hourly") or {}
    ks = sorted(h)[:2]
    print("OK", sid, "hourly:", len(h), "|", [(k, h[k].get("temp"), h[k].get("cat"), h[k].get("prob")) for k in ks])
