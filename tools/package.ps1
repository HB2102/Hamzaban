# Builds everything a release contains into dist\:
#   Hamzaban-Setup.exe  installer (needs Inno Setup 6: https://jrsoftware.org/isinfo.php)
#   hamzaban.exe        portable version
#   SHA256SUMS.txt      checksums
#
#   powershell -ExecutionPolicy Bypass -File tools\package.ps1

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    # Cargo.toml is the only place where the version is written.
    $version = [regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^version = "([^"]+)"').Groups[1].Value
    if (-not $version) { throw "No version found in Cargo.toml" }

    $iscc = @(
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
        "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
        "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
    ) | Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $iscc) { throw "Inno Setup 6 is not installed (https://jrsoftware.org/isinfo.php)" }

    cargo build --release --locked
    if ($LASTEXITCODE) { throw "cargo build failed" }

    New-Item -ItemType Directory -Force dist | Out-Null
    Copy-Item target\release\hamzaban.exe dist\hamzaban.exe -Force

    & $iscc /Qp "/DAppVersion=$version" installer\hamzaban.iss
    if ($LASTEXITCODE) { throw "Inno Setup failed" }

    $sums = foreach ($name in "Hamzaban-Setup.exe", "hamzaban.exe") {
        "$((Get-FileHash dist\$name -Algorithm SHA256).Hash.ToLower())  $name"
    }
    $sums | Out-File dist\SHA256SUMS.txt -Encoding ascii

    Write-Host "Hamzaban $version"
    Get-ChildItem dist | ForEach-Object { Write-Host ("  {0,-20} {1,9:N0} bytes" -f $_.Name, $_.Length) }
}
finally {
    Pop-Location
}
