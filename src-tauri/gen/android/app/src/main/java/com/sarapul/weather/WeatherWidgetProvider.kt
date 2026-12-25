package com.sarapul.weather

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.os.Handler
import android.os.Looper
import android.widget.RemoteViews
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import kotlin.math.roundToInt

/**
 * Home-screen widget: shows the current weather of the selected city.
 * Data source: the app's cache (latest_<city>.json in context.dataDir, written by Rust);
 * if that cache is older than 30 minutes, the widget fetches wttr.in in the background
 * and keeps the result in SharedPreferences, so it stays fresh without opening the app.
 * Tapping the widget opens MainActivity at the hourly chart.
 */
class WeatherWidgetProvider : AppWidgetProvider() {
    override fun onUpdate(context: Context, appWidgetManager: AppWidgetManager, appWidgetIds: IntArray) {
        updateWidgets(context)
        scheduleUpdates(context.applicationContext)
    }

    override fun onEnabled(context: Context) {
        updateWidgets(context)
        scheduleUpdates(context.applicationContext)
    }

    override fun onDisabled(context: Context) {
        timerRunning = false
        handler.removeCallbacksAndMessages(null)
    }

    override fun onReceive(context: Context, intent: Intent) {
        super.onReceive(context, intent)
        when (intent.action) {
            ACTION_REFRESH -> { updateWidgets(context); scheduleUpdates(context.applicationContext) }
            ACTION_FETCH -> fetchAsync(context.applicationContext)
            ACTION_DUMP -> {
                try {
                    val v = build(context)
                    println("WeatherWidget dump: " + v.toString())
                } catch (e: Exception) {
                    println("WeatherWidget dump failed: " + e)
                }
            }
        }
    }

    companion object {
        const val ACTION_REFRESH = "com.sarapul.weather.WIDGET_REFRESH"
        const val ACTION_FETCH = "com.sarapul.weather.WIDGET_FETCH"
        const val ACTION_DUMP = "com.sarapul.weather.WIDGET_DUMP"
        private const val PREFS = "weather_widget"
        private const val REFRESH_AFTER_SEC = 1800L
        private const val UA = "Mozilla/5.0 (Linux; Android 13) weather-widget/1.0"

        @Volatile
        private var fetching = false

        private val handler = Handler(Looper.getMainLooper())
        @Volatile
        private var timerRunning = false

        /// While the app process is alive the widget refreshes from the cache every minute.
        private fun scheduleUpdates(context: Context) {
            if (timerRunning) return
            timerRunning = true
            val app = context.applicationContext
            val tick = object : Runnable {
                override fun run() {
                    if (!timerRunning) return
                    val mgr = AppWidgetManager.getInstance(app)
                    val ids = mgr.getAppWidgetIds(ComponentName(app, WeatherWidgetProvider::class.java))
                    if (ids == null || ids.isEmpty()) {
                        timerRunning = false
                        return
                    }
                    val views = build(app)
                    for (id in ids) mgr.updateAppWidget(id, views)
                    handler.postDelayed(this, 60000L)
                }
            }
            handler.postDelayed(tick, 60000L)
        }

        private fun readJson(context: Context, name: String): JSONObject? {
            return try {
                val f = File(context.dataDir, name)
                if (!f.exists()) return null
                JSONObject(f.readText(Charsets.UTF_8))
            } catch (e: Exception) {
                null
            }
        }

        private fun iconFor(cat: String): String = when (cat) {
            "clear" -> "☀️"
            "partly" -> "⛅"
            "rain", "drizzle", "showers" -> "🌧️"
            "snow", "sleet" -> "❄️"
            "thunder" -> "⛈️"
            "fog" -> "🌫️"
            else -> "☁️"
        }

        private fun catFromText(t: String): String {
            val s = t.lowercase()
            return when {
                s.contains("гроза") -> "thunder"
                s.contains("снег") || s.contains("мокрый") -> "snow"
                s.contains("ливень") || s.contains("дождь") || s.contains("морось") -> "rain"
                s.contains("туман") || s.contains("дымка") -> "fog"
                s.contains("ясно") || s.contains("солнечно") -> "clear"
                s.contains("малооблач") || s.contains("перемен") -> "partly"
                else -> "overcast"
            }
        }

        fun updateWidgets(context: Context) {
            try {
                val mgr = AppWidgetManager.getInstance(context)
                val ids = mgr.getAppWidgetIds(ComponentName(context, WeatherWidgetProvider::class.java))
                if (ids == null || ids.isEmpty()) return
                val views = build(context)
                for (id in ids) mgr.updateAppWidget(id, views)
                val now = System.currentTimeMillis() / 1000
                if (now - lastGoodTs(context) > REFRESH_AFTER_SEC) fetchAsync(context)
            } catch (e: Exception) {
                android.util.Log.e("WeatherWidget", "update failed", e)
            }
        }

        private fun lastGoodTs(context: Context): Long {
            val app = readJson(context, "latest_" + cityId(context) + ".json")
            val appTs = app?.optLong("generated_ts", 0L) ?: 0L
            val p = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            return maxOf(appTs, p.getLong("ts", 0L))
        }

        private fun cityId(context: Context): Int {
            val cfg = readJson(context, "config.json")
            return cfg?.optInt("city_id", 165) ?: 165
        }

        private fun fetchAsync(context: Context) {
            if (fetching) return
            fetching = true
            val app = context.applicationContext
            val lat: Double
            val lon: Double
            val appCache = readJson(app, "latest_" + cityId(app) + ".json")
            if (appCache != null) {
                lat = appCache.optDouble("lat", 56.4616)
                lon = appCache.optDouble("lon", 53.8038)
            } else {
                lat = 56.4616
                lon = 53.8038
            }
            Thread {
                try {
                    val slug = String.format(java.util.Locale.US, "%.4f,%.4f", lat, lon)
                    val url = URL("https://wttr.in/" + slug + "?format=j1&lang=ru")
                    val conn = url.openConnection() as HttpURLConnection
                    conn.connectTimeout = 15000
                    conn.readTimeout = 20000
                    conn.setRequestProperty("User-Agent", UA)
                    val code = conn.responseCode
                    if (code == 200) {
                        val body = conn.inputStream.bufferedReader(Charsets.UTF_8).use { it.readText() }
                        val j = JSONObject(body)
                        val cc = j.optJSONArray("current_condition")?.optJSONObject(0)
                        if (cc != null) {
                            var desc = ""
                            val lang = cc.opt("lang_ru")
                            if (lang is JSONObject) {
                                desc = lang.optString("value", "")
                            } else if (lang is JSONArray && lang.length() > 0) {
                                desc = lang.optJSONObject(0)?.optString("value", "") ?: ""
                            }
                            if (desc.isEmpty()) desc = cc.optJSONArray("weatherDesc")?.optJSONObject(0)?.optString("value", "") ?: ""
                            desc = desc.trim()
                            if (desc.isNotEmpty() && desc.first() in 'A'..'z') {
                                // fallback if the server ignored lang=ru
                                val s = desc.lowercase()
                                desc = when {
                                    s.contains("thunder") -> "Гроза"
                                    s.contains("snow") || s.contains("sleet") || s.contains("blizzard") -> "Снег"
                                    s.contains("rain") || s.contains("drizzle") || s.contains("shower") -> "Дождь"
                                    s.contains("fog") || s.contains("mist") || s.contains("haze") -> "Туман"
                                    s.contains("clear") || s.contains("sunny") -> "Ясно"
                                    s.contains("partly") -> "Малооблачно"
                                    else -> "Пасмурно"
                                }
                            }
                            val tmax: Double
                            val tmin: Double
                            val day = j.optJSONArray("weather")?.optJSONObject(0)
                            if (day != null) {
                                tmax = day.optString("maxtempC", "NaN").toDoubleOrNull() ?: Double.NaN
                                tmin = day.optString("mintempC", "NaN").toDoubleOrNull() ?: Double.NaN
                            } else {
                                tmax = Double.NaN; tmin = Double.NaN
                            }
                            val temp = cc.optString("temp_C", "NaN").toDoubleOrNull() ?: Double.NaN
                            val p = app.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
                            p.edit()
                                .putLong("ts", System.currentTimeMillis() / 1000)
                                .putString("temp", if (temp.isNaN()) "" else temp.toString())
                                .putString("desc", desc)
                                .putString("cat", catFromText(desc))
                                .putString("tmax", if (tmax.isNaN()) "" else tmax.toString())
                                .putString("tmin", if (tmin.isNaN()) "" else tmin.toString())
                                .apply()
                        }
                    }
                    conn.disconnect()
                } catch (e: Exception) {
                    android.util.Log.w("WeatherWidget", "wttr fetch failed: " + e.message)
                } finally {
                    fetching = false
                    println("WeatherWidget prefs now: " + app.getSharedPreferences(PREFS, Context.MODE_PRIVATE).all)
                    val mgr = AppWidgetManager.getInstance(app)
                    val ids = mgr.getAppWidgetIds(ComponentName(app, WeatherWidgetProvider::class.java))
                    if (ids != null && ids.isNotEmpty()) {
                        val views = build(app)
                        for (id in ids) mgr.updateAppWidget(id, views)
                    }
                }
            }.start()
        }

        private fun build(context: Context): RemoteViews {
            val rv = RemoteViews(context.packageName, R.layout.weather_widget)
            val intent = Intent(context, MainActivity::class.java)
            intent.flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP
            val pi = PendingIntent.getActivity(
                context, 0, intent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
            )
            rv.setOnClickPendingIntent(R.id.widgetRoot, pi)

            val app = readJson(context, "latest_" + cityId(context) + ".json")
            val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            val appTs = app?.optLong("generated_ts", 0L) ?: 0L
            val prefTs = prefs.getLong("ts", 0L)
            val nowSec = System.currentTimeMillis() / 1000
            // The app cache has the Russian consensus text; prefer it while it is under 6 hours old,
            // even if the widget's own wttr fetch is newer.
            val appFresh = app != null && appTs > 0 && nowSec - appTs < 6 * 3600
            val usePrefs = !appFresh && prefTs > appTs

            var cityLine = "Погода"
            var temp = Double.NaN
            var desc = ""
            var cat = ""
            var tmax = Double.NaN
            var tmin = Double.NaN
            var updTs = 0L
            var showRange = true

            if (app != null && !usePrefs) {
                val city = app.optString("city", "Погода")
                val region = app.optString("region", "")
                cityLine = if (region.isNotEmpty()) city + " · " + region.substringBefore(",") else city
                val cur = app.optJSONObject("current")
                temp = cur?.optDouble("temp", Double.NaN) ?: Double.NaN
                cat = cur?.optString("cat", "") ?: ""
                desc = cur?.optString("desc", "") ?: ""
                val days = app.optJSONArray("days")
                if (days != null) {
                    for (i in 0 until days.length()) {
                        val d = days.optJSONObject(i) ?: continue
                        if (d.optBoolean("is_today", i == 0)) {
                            tmax = d.optDouble("tmax", Double.NaN)
                            tmin = d.optDouble("tmin", Double.NaN)
                            break
                        }
                    }
                }
                updTs = appTs
            } else if (prefTs > 0) {
                cityLine = if (app != null) {
                    val city = app.optString("city", "Погода")
                    val region = app.optString("region", "")
                    if (region.isNotEmpty()) city + " · " + region.substringBefore(",") else city
                } else "Погода"
                temp = prefs.getString("temp", "")?.toDoubleOrNull() ?: Double.NaN
                desc = prefs.getString("desc", "") ?: ""
                cat = prefs.getString("cat", "") ?: ""
                tmax = prefs.getString("tmax", "")?.toDoubleOrNull() ?: Double.NaN
                tmin = prefs.getString("tmin", "")?.toDoubleOrNull() ?: Double.NaN
                updTs = prefTs
            }

            rv.setTextViewText(R.id.wCity, cityLine)
            if (desc.isEmpty() && temp.isNaN()) {
                rv.setTextViewText(R.id.wIcon, "☁️")
                rv.setTextViewText(R.id.wTemp, "…")
                rv.setTextViewText(R.id.wDesc, "откройте приложение — загружаю прогноз")
                rv.setTextViewText(R.id.wRange, "")
                rv.setTextViewText(R.id.wUpdated, "")
                return rv
            }
            rv.setTextViewText(R.id.wIcon, iconFor(cat))
            rv.setTextViewText(R.id.wTemp, if (temp.isNaN()) "—" else temp.roundToInt().toString() + "°")
            rv.setTextViewText(R.id.wDesc, if (desc.isNotEmpty() && desc != "—") desc else "—")
            if (showRange) {
                val parts = ArrayList<String>()
                if (!tmax.isNaN()) parts.add("днём " + tmax.roundToInt() + "°")
                if (!tmin.isNaN()) parts.add("ночью " + tmin.roundToInt() + "°")
                rv.setTextViewText(R.id.wRange, parts.joinToString(" · "))
            }
            val upd = if (updTs > 0) {
                val fmt = java.text.SimpleDateFormat("HH:mm", java.util.Locale.getDefault())
                "обновлено " + fmt.format(java.util.Date(updTs * 1000))
            } else ""
            rv.setTextViewText(R.id.wUpdated, upd)
            return rv
        }
    }
}
