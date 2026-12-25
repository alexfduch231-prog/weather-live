package com.sarapul.weather

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.widget.Toast
import androidx.core.content.FileProvider
import java.io.File

/// Installs a downloaded update APK through the system package installer.
object ApkInstaller {
  @JvmStatic
  fun install(context: Context, path: String) {
    Handler(Looper.getMainLooper()).post {
      try {
        val file = File(path)
        if (!file.exists()) {
          Toast.makeText(context, "Файл обновления не найден", Toast.LENGTH_LONG).show()
          return@post
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O &&
          !context.packageManager.canRequestPackageInstalls()) {
          Toast.makeText(context, "Разреши установку из этого приложения и нажми «Обновить» ещё раз", Toast.LENGTH_LONG).show()
          val settings = Intent(
            Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
            Uri.parse("package:" + context.packageName)
          )
          settings.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
          context.startActivity(settings)
          return@post
        }
        val uri = FileProvider.getUriForFile(context, context.packageName + ".fileprovider", file)
        val intent = Intent(Intent.ACTION_VIEW).apply {
          setDataAndType(uri, "application/vnd.android.package-archive")
          addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        context.startActivity(intent)
      } catch (e: Exception) {
        Toast.makeText(context, "Не смог запустить установку: " + e.message, Toast.LENGTH_LONG).show()
      }
    }
  }
}
