# Optional helper to fetch official genymobile/scrcpy Windows x64 release into GhostifyCast/tools/scrcpy
$ErrorActionPreference = "Stop"
$dest = Join-Path $PSScriptRoot "..\tools\scrcpy"
New-Item -ItemType Directory -Force -Path $dest | Out-Null

Write-Host "Fetching latest genymobile/scrcpy release metadata..." -ForegroundColor Cyan
$rel = Invoke-RestMethod -Uri "https://api.github.com/repos/genymobile/scrcpy/releases/latest"
$asset = $rel.assets | Where-Object { $_.name -match "scrcpy-win64-v.*\.zip$" } | Select-Object -First 1
if (-not $asset) { throw "Could not find scrcpy win64 zip asset." }

$zip = Join-Path $env:TEMP $asset.name
Write-Host "Downloading $($asset.name)..." -ForegroundColor Cyan
Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $zip

$tmp = Join-Path $env:TEMP "scrcpy_extract"
if (Test-Path $tmp) { Remove-Item -Recurse -Force $tmp }
Expand-Archive -Path $zip -DestinationPath $tmp -Force

$inner = Get-ChildItem $tmp -Directory | Select-Object -First 1
Copy-Item "$($inner.FullName)\*" $dest -Recurse -Force
Remove-Item -Recurse -Force $tmp, $zip

Write-Host "scrcpy $($rel.tag_name) installed into $dest" -ForegroundColor Green
