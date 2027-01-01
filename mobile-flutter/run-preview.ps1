param(
  [ValidateSet('chrome', 'edge', 'web-server')]
  [string]$Device = 'chrome',
  [int]$Port = 8765
)

$env:PUB_HOSTED_URL = "https://pub.flutter-io.cn"
$env:FLUTTER_STORAGE_BASE_URL = "https://storage.flutter-io.cn"
$flutter = "E:\flutter\bin\flutter.bat"

if (!(Test-Path $flutter)) {
  Write-Error "Flutter SDK not found at $flutter"
  exit 1
}

Push-Location $PSScriptRoot
try {
  if ($Device -eq 'web-server') {
    & $flutter run -d web-server --web-hostname 127.0.0.1 --web-port $Port
  } else {
    & $flutter run -d $Device --web-port $Port
  }
} finally {
  Pop-Location
}
