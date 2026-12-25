# Build an APK for Android (arm64) from weather-live (ASCII-only: Windows PowerShell 5 reads UTF-8 as ANSI).
# Default = debug APK, -Release = signed release APK (needs src-tauri/gen/android/keystore.properties).
# On windows-gnu cdylib breaks the desktop link, so crate-type is switched to cdylib for the Android build
# and restored afterwards.
param([switch]$Release)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$cargo = Join-Path $root 'src-tauri\Cargo.toml'
$sb = [System.IO.File]::ReadAllText($cargo)
$orig = 'crate-type = ["staticlib", "rlib"]'
$android = 'crate-type = ["cdylib", "staticlib", "rlib"]'
if ($sb -notmatch [regex]::Escape($orig)) { throw 'Cargo.toml: crate-type original line not found' }
try {
  [System.IO.File]::WriteAllText($cargo, $sb.Replace($orig, $android))
  $sdk = $env:ANDROID_HOME; if (-not $sdk) { $sdk = Join-Path $env:LOCALAPPDATA 'Android\Sdk' }
  $env:ANDROID_HOME = $sdk
  $ndk = Get-ChildItem (Join-Path $sdk 'ndk') -Directory | Sort-Object Name -Descending | Select-Object -First 1
  if ($ndk) { $env:NDK_HOME = $ndk.FullName }
  $tmp = Join-Path $root '.tmpbuild'; New-Item -ItemType Directory -Force -Path $tmp | Out-Null
  $env:TMP = $tmp; $env:TEMP = $tmp; $env:TMPDIR = $tmp
  Push-Location $root
  try {
    if ($Release) { & npx tauri android build --apk --target aarch64 }
    else { & npx tauri android build --apk --debug --target aarch64 }
  } finally { Pop-Location }
  if ($LASTEXITCODE -ne 0) { throw "android build failed: $LASTEXITCODE" }
  Get-ChildItem (Join-Path $root 'src-tauri\gen\android\app\build\outputs\apk') -Recurse -Filter *.apk | ForEach-Object { Write-Host "APK: $($_.FullName) ($([math]::Round($_.Length/1MB,1)) MB)" }
} finally {
  [System.IO.File]::WriteAllText($cargo, $sb)
}