# -*- coding: utf-8 -*-
"""Собирает web/cities.json из открытого справочника городов России (hflabs/city, city.csv).
Запуск: py tools/make_cities.py  (city.csv скачается в data-src/, если его нет)"""
import csv, json, os, sys, urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
CSV_PATH = os.path.join(ROOT, 'data-src', 'city.csv')
OUT_PATH = os.path.join(ROOT, 'web', 'cities.json')
URL = 'https://raw.githubusercontent.com/hflabs/city/master/city.csv'

def region_label(rtype, region):
    rt = (rtype or '').strip()
    reg = (region or '').strip()
    if rt == 'обл':
        return reg + (' обл.' if not reg.endswith('обл.') else '')
    if rt == 'край':
        return reg if reg.endswith('край') else reg + ' край'
    if rt in ('АО', 'Аобл'):
        return reg if reg.endswith('АО') else reg + ' АО'
    return reg

def main():
    if not os.path.exists(CSV_PATH):
        os.makedirs(os.path.dirname(CSV_PATH), exist_ok=True)
        print('downloading', URL)
        urllib.request.urlretrieve(URL, CSV_PATH)
    cities = []
    with open(CSV_PATH, encoding='utf-8') as f:
        for r in csv.DictReader(f):
            name = (r.get('city') or '').strip() or (r.get('settlement') or '').strip() or (r.get('area') or '').strip() or (r.get('region') or '').strip()
            if not name:
                continue
            try:
                lat = round(float(r['geo_lat']), 4)
                lon = round(float(r['geo_lon']), 4)
                pop = int(r['population'] or 0)
                tzh = r['timezone'].replace('UTC', '').strip()
                tz = int(float(tzh) * 3600)
            except Exception as e:
                print('skip', name, e); continue
            cities.append({'name': name, 'region': region_label(r['region_type'], r['region']), 'lat': lat, 'lon': lon, 'pop': pop, 'tz': tz})
    # стабильный порядок: по населению (крупные сверху), затем по имени; id = индекс
    cities.sort(key=lambda c: (-c['pop'], c['name']))
    out = []
    seen = set()
    for i, c in enumerate(cities):
        cid = i + 1
        out.append({'id': cid, **c})
        seen.add((c['name'], c['region']))
    data = {'source': URL, 'count': len(out), 'cities': out}
    os.makedirs(os.path.dirname(OUT_PATH), exist_ok=True)
    with open(OUT_PATH, 'w', encoding='utf-8') as f:
        json.dump(data, f, ensure_ascii=False, separators=(',', ':'))
    print('written', OUT_PATH, 'cities:', len(out), 'bytes:', os.path.getsize(OUT_PATH))
    sar = [c for c in out if c['name'] == 'Сарапул']
    print('sarapul:', sar)
    print('moscow:', [c for c in out if c['name'] == 'Москва'])

if __name__ == '__main__':
    sys.stdout.reconfigure(encoding='utf-8')
    main()
