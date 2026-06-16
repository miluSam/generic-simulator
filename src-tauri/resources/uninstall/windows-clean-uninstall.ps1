[CmdletBinding()]
param(
  [string]$SettingsPath,
  [switch]$SkipUninstaller,
  [switch]$Force
)

chcp 65001 > $null
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = "Stop"

function Write-Info {
  param([string]$Message)
  Write-Host "[信息] $Message" -ForegroundColor Cyan
}

function Write-Warn {
  param([string]$Message)
  Write-Host "[注意] $Message" -ForegroundColor Yellow
}

function Write-Ok {
  param([string]$Message)
  Write-Host "[完成] $Message" -ForegroundColor Green
}

function Find-SettingsPath {
  param([string]$ExplicitPath)

  if ($ExplicitPath) {
    if (Test-Path -LiteralPath $ExplicitPath) {
      return (Resolve-Path -LiteralPath $ExplicitPath).Path
    }
    throw "指定的设置文件不存在：$ExplicitPath"
  }

  $candidates = @(
    (Join-Path $env:APPDATA "com.generic.simulator.desktop\settings.json"),
    (Join-Path $env:LOCALAPPDATA "com.generic.simulator.desktop\settings.json"),
    (Join-Path $env:APPDATA "通用模拟器\settings.json"),
    (Join-Path $env:LOCALAPPDATA "通用模拟器\settings.json")
  )

  foreach ($candidate in $candidates) {
    if (Test-Path -LiteralPath $candidate) {
      return (Resolve-Path -LiteralPath $candidate).Path
    }
  }

  return $null
}

function Read-Settings {
  param([string]$ResolvedSettingsPath)

  if (-not $ResolvedSettingsPath) {
    return $null
  }

  return Get-Content -LiteralPath $ResolvedSettingsPath -Encoding UTF8 -Raw | ConvertFrom-Json
}

function Stop-GenericSimulatorProcesses {
  $targets = @("generic-simulator-desktop", "generic_simulator_desktop", "通用模拟器")
  $running = Get-Process -ErrorAction SilentlyContinue | Where-Object {
    $targets -contains $_.ProcessName
  }

  foreach ($process in $running) {
    Write-Info "关闭正在运行的进程：$($process.ProcessName) [$($process.Id)]"
    Stop-Process -Id $process.Id -Force -ErrorAction SilentlyContinue
  }
}

function Get-UninstallCommand {
  $registryPaths = @(
    "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*",
    "HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*",
    "HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*"
  )

  foreach ($path in $registryPaths) {
    $item = Get-ItemProperty -Path $path -ErrorAction SilentlyContinue | Where-Object {
      $_.DisplayName -eq "通用模拟器" -or $_.DisplayName -like "*通用模拟器*"
    } | Select-Object -First 1

    if ($item) {
      if ($item.QuietUninstallString) {
        return [string]$item.QuietUninstallString
      }
      if ($item.UninstallString) {
        return [string]$item.UninstallString
      }
    }
  }

  return $null
}

function Invoke-UninstallCommand {
  param([string]$CommandText)

  if (-not $CommandText) {
    Write-Warn "没有在注册表里找到卸载器，跳过程序卸载步骤。"
    return
  }

  $command = $CommandText.Trim()
  if (-not $command) {
    return
  }

  if ($command -match '^"([^"]+)"\s*(.*)$') {
    $filePath = $Matches[1]
    $arguments = $Matches[2]
  } elseif ($command -match '^(\S+)\s*(.*)$') {
    $filePath = $Matches[1]
    $arguments = $Matches[2]
  } else {
    Write-Warn "无法解析卸载命令：$command"
    return
  }

  if (-not $arguments -and $filePath -match '(?i)uninstall.*\.exe$') {
    $arguments = "/S"
  }

  Write-Info "执行卸载器：$filePath $arguments"
  Start-Process -FilePath $filePath -ArgumentList $arguments -Wait
}

function Remove-PathSafe {
  param([string]$TargetPath)

  if (-not $TargetPath) {
    return
  }

  if (-not (Test-Path -LiteralPath $TargetPath)) {
    return
  }

  $item = Get-Item -LiteralPath $TargetPath -Force
  if ($item.PSIsContainer) {
    Remove-Item -LiteralPath $TargetPath -Recurse -Force
    Write-Ok "已删除目录：$TargetPath"
  } else {
    Remove-Item -LiteralPath $TargetPath -Force
    Write-Ok "已删除文件：$TargetPath"
  }
}

function Remove-DirectoryIfEmpty {
  param([string]$TargetPath)

  if (-not $TargetPath) {
    return
  }

  if (-not (Test-Path -LiteralPath $TargetPath)) {
    return
  }

  $item = Get-Item -LiteralPath $TargetPath -Force
  if (-not $item.PSIsContainer) {
    return
  }

  if ((Get-ChildItem -LiteralPath $TargetPath -Force | Measure-Object).Count -eq 0) {
    Remove-Item -LiteralPath $TargetPath -Force
    Write-Ok "已清理空目录：$TargetPath"
  }
}

$resolvedSettingsPath = Find-SettingsPath -ExplicitPath $SettingsPath
$settings = Read-Settings -ResolvedSettingsPath $resolvedSettingsPath

$cleanupTargets = New-Object System.Collections.Generic.List[string]
$postCleanupEmptyDirs = New-Object System.Collections.Generic.List[string]
if ($settings) {
  if ($settings.databasePath) {
    $cleanupTargets.Add([string]$settings.databasePath)
    $postCleanupEmptyDirs.Add((Split-Path -Path ([string]$settings.databasePath) -Parent))
  }
  if ($settings.vectorDir) {
    $vectorRoot = [string]$settings.vectorDir
    $vectorEmbeddingRoot = Join-Path $vectorRoot "embedding-models"
    $cleanupTargets.Add((Join-Path $vectorEmbeddingRoot "bge-small-zh-v1.5"))
    $cleanupTargets.Add((Join-Path $vectorRoot "lancedb"))
    $cleanupTargets.Add((Join-Path $vectorRoot "memory-index"))
    $cleanupTargets.Add((Join-Path $vectorRoot "world-knowledge-index"))
    $postCleanupEmptyDirs.Add($vectorEmbeddingRoot)
    $postCleanupEmptyDirs.Add($vectorRoot)
  }
  if ($settings.logDir) {
    $logRoot = [string]$settings.logDir
    $cleanupTargets.Add((Join-Path $logRoot "generic-simulator"))
    $cleanupTargets.Add((Join-Path $logRoot "generic-simulator-desktop"))
    $cleanupTargets.Add((Join-Path $logRoot "tauri-plugin-log"))
    $postCleanupEmptyDirs.Add($logRoot)
  }
}
if ($resolvedSettingsPath) {
  $cleanupTargets.Add((Split-Path -Path $resolvedSettingsPath -Parent))
}

$uniqueTargets = $cleanupTargets | Where-Object { $_ } | Select-Object -Unique

Write-Host ""
Write-Host "将执行“通用模拟器”干净卸载：" -ForegroundColor White
if (-not $SkipUninstaller) {
  Write-Host "1. 运行安装包卸载器" -ForegroundColor Gray
}
Write-Host "2. 仅删除本项目的数据库文件、内置向量模型目录、向量索引目录、项目日志目录和应用数据目录" -ForegroundColor Gray
foreach ($target in $uniqueTargets) {
  Write-Host "   - $target" -ForegroundColor DarkGray
}
Write-Host ""

if (-not $Force) {
  $confirmed = Read-Host "输入 YES 继续"
  if ($confirmed -ne "YES") {
    Write-Warn "已取消。"
    exit 0
  }
}

Stop-GenericSimulatorProcesses

if (-not $SkipUninstaller) {
  $uninstallCommand = Get-UninstallCommand
  Invoke-UninstallCommand -CommandText $uninstallCommand
}

foreach ($target in $uniqueTargets) {
  Remove-PathSafe -TargetPath $target
}

foreach ($dir in ($postCleanupEmptyDirs | Where-Object { $_ } | Select-Object -Unique)) {
  Remove-DirectoryIfEmpty -TargetPath $dir
}

Write-Ok "干净卸载完成。"
