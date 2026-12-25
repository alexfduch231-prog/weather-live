package com.sarapul.weather

import android.appwidget.AppWidgetManager
import android.content.ComponentName
import android.content.Context
import android.content.SharedPreferences
import android.os.Build
import android.os.Bundle
import androidx.activity.enableEdgeToEdge

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    maybeOfferWidget()
  }

  override fun onResume() {
    super.onResume()
    try {
      WeatherWidgetProvider.updateWidgets(this)
    } catch (e: Exception) {
      android.util.Log.e("WeatherWidget", "onResume update failed", e)
    }
  }

  /// First launch: offer to pin the weather widget on the home screen (system dialog, Android 8+).
  private fun maybeOfferWidget() {
    try {
      if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
      val mgr = AppWidgetManager.getInstance(this)
      val provider = ComponentName(this, WeatherWidgetProvider::class.java)
      if (mgr.isRequestPinAppWidgetSupported) {
        val prefs: SharedPreferences = getSharedPreferences("weather_widget", Context.MODE_PRIVATE)
        if (!prefs.getBoolean("pin_offered", false)) {
          prefs.edit().putBoolean("pin_offered", true).apply()
          val ids = mgr.getAppWidgetIds(provider)
          if (ids == null || ids.isEmpty()) {
            mgr.requestPinAppWidget(provider, null, null)
          }
        }
      }
    } catch (e: Exception) {
      android.util.Log.e("WeatherWidget", "pin request failed", e)
    }
  }
}
