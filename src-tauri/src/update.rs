use serde_json::{json, Value};
#[cfg(desktop)]
use tauri_plugin_updater::UpdaterExt;

#[tauri::command]
pub async fn check_update(app: tauri::AppHandle) -> Result<Value, String> {
    #[cfg(desktop)]
    {
        let updater = app.updater().map_err(|e| format!("updater: {e}"))?;
        let res = updater.check().await.map_err(|e| format!("проверка обновлений: {e}"))?;
        return Ok(match res {
            Some(u) => json!({
                "available": true,
                "version": u.version.to_string(),
                "current": u.current_version.to_string(),
                "notes": u.body,
                "date": u.date.map(|d| d.to_string()),
                "platform": "desktop"
            }),
            None => json!({"available": false, "current": env!("CARGO_PKG_VERSION"), "platform": "desktop"}),
        });
    }
    #[cfg(mobile)]
    {
        let _ = app;
        return tauri::async_runtime::spawn_blocking(check_android).await.map_err(|e| e.to_string())?;
    }
}

#[tauri::command]
pub async fn install_update(app: tauri::AppHandle) -> Result<Value, String> {
    #[cfg(desktop)]
    {
        use tauri::Emitter;
        let updater = app.updater().map_err(|e| format!("updater: {e}"))?;
        let update = updater
            .check()
            .await
            .map_err(|e| format!("проверка обновлений: {e}"))?
            .ok_or_else(|| "уже установлена последняя версия".to_string())?;
        let a1 = app.clone();
        let a2 = app.clone();
        update
            .download_and_install(
                move |downloaded: usize, total: Option<u64>| {
                    let _ = a1.emit(
                        "update-progress",
                        json!({"phase":"downloading","downloaded":downloaded as u64,"total":total.unwrap_or(0)}),
                    );
                },
                move || {
                    let _ = a2.emit("update-progress", json!({"phase":"installing"}));
                },
            )
            .await
            .map_err(|e| format!("установка обновления: {e}"))?;
        app.restart();
        #[allow(unreachable_code)]
        return Ok(json!({"ok": true, "restarting": true}));
    }
    #[cfg(mobile)]
    {
        install_android(app).await
    }
}

#[cfg(mobile)]
const RELEASES_API: &str =
    "https://api.github.com/repos/alexfduch231-prog/weather-live/releases/latest";

#[cfg(mobile)]
fn github_client() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .user_agent(concat!("weather-live/", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())
}

#[cfg(mobile)]
fn is_newer(latest: &str, current: &str) -> bool {
    fn core(v: &str) -> (u64, u64, u64) {
        let base = v.trim_start_matches('v').split(['-', '+']).next().unwrap_or("");
        let mut it = base.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
        (
            it.next().unwrap_or(0),
            it.next().unwrap_or(0),
            it.next().unwrap_or(0),
        )
    }
    let l = latest.trim_start_matches('v');
    let c = current.trim_start_matches('v');
    if l.contains('-') && !c.contains('-') && core(l) == core(c) {
        return false;
    }
    core(l) > core(c)
}

#[cfg(mobile)]
fn asset_sha256(
    client: &reqwest::blocking::Client,
    assets: &[Value],
    asset_name: &str,
) -> Option<String> {
    let sums = assets
        .iter()
        .find(|a| a["name"].as_str() == Some("SHA256SUMS"))?;
    let url = sums["browser_download_url"].as_str()?;
    let text = client.get(url).send().ok()?.text().ok()?;
    for line in text.lines() {
        let mut it = line.split_whitespace();
        let (Some(hash), Some(fname)) = (it.next(), it.next()) else {
            continue;
        };
        if fname.trim_start_matches('*') == asset_name {
            return Some(hash.to_lowercase());
        }
    }
    None
}

#[cfg(mobile)]
fn check_android() -> Result<Value, String> {
    let client = github_client()?;
    let body = client
        .get(RELEASES_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .map_err(|e| format!("GitHub: {e}"))?
        .error_for_status()
        .map_err(|e| format!("GitHub: {e}"))?
        .text()
        .map_err(|e| format!("GitHub: {e}"))?;
    let rel: Value = serde_json::from_str(&body).map_err(|e| format!("GitHub JSON: {e}"))?;
    let version = rel["tag_name"]
        .as_str()
        .unwrap_or("")
        .trim_start_matches('v')
        .to_string();
    let current = env!("CARGO_PKG_VERSION").to_string();
    if version.is_empty() || !is_newer(&version, &current) {
        return Ok(json!({"available": false, "current": current, "version": version, "platform": "android"}));
    }
    let assets = rel["assets"].as_array().cloned().unwrap_or_default();
    let apk = assets
        .iter()
        .find(|a| {
            a["name"]
                .as_str()
                .map(|n| n.ends_with(".apk"))
                .unwrap_or(false)
        })
        .cloned()
        .ok_or_else(|| "в релизе нет APK".to_string())?;
    let name = apk["name"].as_str().unwrap_or("weather-live.apk").to_string();
    let url = apk["browser_download_url"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let size = apk["size"].as_u64().unwrap_or(0);
    let sha256 = asset_sha256(&client, &assets, &name).unwrap_or_default();
    Ok(json!({
        "available": true,
        "version": version,
        "current": current,
        "notes": rel["body"].as_str().unwrap_or(""),
        "url": url,
        "name": name,
        "size": size,
        "sha256": sha256,
        "platform": "android"
    }))
}

#[cfg(mobile)]
fn download_apk(
    url: &str,
    path: &std::path::Path,
    sha: &str,
    app: &tauri::AppHandle,
) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    use std::io::{Read, Write};
    use tauri::Emitter;
    let client = github_client()?;
    let mut resp = client
        .get(url)
        .send()
        .map_err(|e| format!("скачивание: {e}"))?
        .error_for_status()
        .map_err(|e| format!("скачивание: {e}"))?;
    let total = resp.content_length().unwrap_or(0);
    let mut file = std::fs::File::create(path).map_err(|e| format!("файл: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    let mut downloaded: u64 = 0;
    let mut last_emit: u64 = 0;
    loop {
        let n = resp.read(&mut buf).map_err(|e| format!("скачивание: {e}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|e| format!("файл: {e}"))?;
        hasher.update(&buf[..n]);
        downloaded += n as u64;
        if downloaded - last_emit >= 262144 || downloaded == total {
            last_emit = downloaded;
            let _ = app.emit(
                "update-progress",
                json!({"phase":"downloading","downloaded":downloaded,"total":total}),
            );
        }
    }
    let _ = file.sync_all();
    let got = format!("{:x}", hasher.finalize());
    if sha.is_empty() || got != sha.to_lowercase() {
        let _ = std::fs::remove_file(path);
        return Err("контрольная сумма APK не совпала".to_string());
    }
    Ok(())
}

#[cfg(target_os = "android")]
fn launch_installer(path: &str) -> Result<(), String> {
    use jni::objects::{JObject, JValue};
    let android = ndk_context::android_context();
    let raw_vm = android.vm().cast::<jni::sys::JavaVM>();
    let vm = unsafe { jni::JavaVM::from_raw(raw_vm) }.map_err(|e| format!("vm: {e}"))?;
    let mut env = vm
        .attach_current_thread()
        .map_err(|e| format!("attach: {e}"))?;
    let context = unsafe { JObject::from_raw(android.context() as jni::sys::jobject) };
    // find_class on a native thread only sees the system class loader, so app classes
    // must be resolved through the application context's own class loader.
    let loader = env
        .call_method(&context, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])
        .and_then(|v| v.l());
    let loader = match loader {
        Ok(v) => v,
        Err(e) => {
            let _ = env.exception_clear();
            return Err(format!("getClassLoader: {e}"));
        }
    };
    let class_name = env
        .new_string("com.sarapul.weather.ApkInstaller")
        .map_err(|e| e.to_string())?;
    let loaded = env
        .call_method(
            &loader,
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[JValue::Object(&class_name)],
        )
        .and_then(|v| v.l());
    let loaded = match loaded {
        Ok(v) => v,
        Err(e) => {
            let _ = env.exception_clear();
            return Err(format!("loadClass ApkInstaller: {e}"));
        }
    };
    let class = jni::objects::JClass::from(loaded);
    let jpath = env.new_string(path).map_err(|e| e.to_string())?;
    if let Err(e) = env.call_static_method(
        class,
        "install",
        "(Landroid/content/Context;Ljava/lang/String;)V",
        &[JValue::Object(&context), JValue::Object(&jpath)],
    ) {
        let _ = env.exception_clear();
        return Err(format!("ApkInstaller.install: {e}"));
    }
    Ok(())
}

#[cfg(mobile)]
async fn install_android(app: tauri::AppHandle) -> Result<Value, String> {
    use tauri::{Emitter, Manager};
    let info = tauri::async_runtime::spawn_blocking(check_android)
        .await
        .map_err(|e| e.to_string())??;
    if info["available"].as_bool() != Some(true) {
        return Ok(json!({"ok": true, "updated": false, "reason": "already latest"}));
    }
    let url = info["url"].as_str().unwrap_or("").to_string();
    let sha = info["sha256"].as_str().unwrap_or("").to_string();
    if url.is_empty() || sha.is_empty() {
        return Err("в релизе нет APK или SHA256SUMS".to_string());
    }
    let dir = app.path().app_cache_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let version = info["version"].as_str().unwrap_or("new");
    let path = dir.join(format!("update-{version}.apk"));
    let _ = std::fs::remove_file(&path);
    let app2 = app.clone();
    let path2 = path.clone();
    tauri::async_runtime::spawn_blocking(move || download_apk(&url, &path2, &sha, &app2))
        .await
        .map_err(|e| e.to_string())??;
    let _ = app.emit("update-progress", json!({"phase":"installing"}));
    #[cfg(target_os = "android")]
    launch_installer(path.to_string_lossy().as_ref())?;
    Ok(json!({"ok": true, "started": true}))
}
