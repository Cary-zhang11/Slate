<#
.SYNOPSIS
Slate 原生媒体主线真机复测脚本。

.DESCRIPTION
默认执行：
1. 关闭旧的 device-console-app 进程，避免 target/debug/device-console-app.exe 被占用。
2. 校验真机证据清单 JSON。
3. 运行 D3D11 presenter 专项单测。
4. 构建桌面端。
5. 使用全新的 WebView2 用户数据目录启动应用，并打印手动复测步骤。

脚本每次启动前都会删除 `evidence/local/webview2-fresh`，避免复用 WebView2 用户缓存。
启动后请在 UI 中点击“真”，观察是否出现“原生真机视频已启动”。
若仍走 WebCodecs fallback，请复制完整提示，尤其是“原生失败原因”后半段。
#>

param(
    [switch]$NoCloseApp,
    [switch]$NoTests,
    [string]$AppName = "device-console-app"
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

function Write-Step {
    param([string]$Message)
    Write-Host "`n==> $Message" -ForegroundColor Cyan
}

function Assert-LastExitCode {
    param([string]$Message)
    if ($LASTEXITCODE -ne 0) {
        throw "$Message (exit code $LASTEXITCODE)"
    }
}

if (-not $NoCloseApp) {
    Write-Step "关闭旧 Slate 进程（如需保留请加 -NoCloseApp）"
    $processes = @(Get-Process -Name $AppName -ErrorAction SilentlyContinue)
    if ($processes.Count -gt 0) {
        $processes | Stop-Process -Force
        Start-Sleep -Milliseconds 800
        Write-Host "已关闭 $($processes.Count) 个 $AppName 进程。"
    } else {
        Write-Host "没有发现正在运行的 $AppName 进程。"
    }
}

if (-not $NoTests) {
    Write-Step "校验证据清单 JSON"
    node -e "JSON.parse(require('fs').readFileSync('evidence/manifests/scrcpy-v5-control-channel-2026-11-20.json','utf8')); console.log('manifest-json-ok')"
    Assert-LastExitCode "manifest JSON 校验失败"

    Write-Step "运行 D3D11 presenter 专项单测"
    cargo test -p device-console-host-windows d3d11_presenter::tests
    Assert-LastExitCode "D3D11 presenter 单测失败"
}

Write-Step "构建 device-console-app"
cargo build -p device-console-app
Assert-LastExitCode "构建失败；若提示拒绝访问，请先关闭旧 Slate 进程后重试"

$exe = Join-Path $root 'target/debug/device-console-app.exe'
if (-not (Test-Path $exe)) {
    throw "未找到构建产物：$exe"
}

$manualSteps = @"

==> 手动复测步骤
1. 应用启动后连接真实 Android 设备。
2. 点击“真”启动真机视频。
3. 预期提示：原生真机视频已启动。
4. 若仍显示“WebCodecs 回退真机视频已启动”，请复制完整提示，尤其是“原生失败原因”后半段。

"@

Write-Host $manualSteps -ForegroundColor Yellow

$exeInfo = Get-Item $exe
$exeHash = (Get-FileHash $exe -Algorithm SHA256).Hash
Write-Host "exe-last-write=$($exeInfo.LastWriteTime)"
Write-Host "exe-sha256=$exeHash"

$webviewUserData = Join-Path $root 'evidence/local/webview2-fresh'
New-Item -ItemType Directory -Force (Split-Path -Parent $webviewUserData) | Out-Null
Remove-Item -Recurse -Force $webviewUserData -ErrorAction SilentlyContinue
$env:WEBVIEW2_USER_DATA_FOLDER = $webviewUserData
Write-Step "WebView2 使用全新用户数据目录：$webviewUserData"

Write-Step "启动 $exe"
& $exe
exit $LASTEXITCODE
