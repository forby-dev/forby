param(
    [string]$MakeNsis,
    [string]$VCRuntimeDir,
    [switch]$SkipBuild,
    [string]$OutputName
)
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    $target = 'x86_64-pc-windows-msvc'
    $metadata = cargo metadata --locked --format-version 1 --filter-platform $target
    if ($LASTEXITCODE -ne 0) { throw 'Could not read Cargo metadata.' }
    $manifest = (Resolve-Path Cargo.toml).Path
    $metadata = $metadata | ConvertFrom-Json
    $packages = $metadata.packages
    $packageVersion = ($packages | Where-Object { $_.manifest_path -eq $manifest }).version
    if ($packageVersion -notmatch '^\d+\.\d+\.\d+$') { throw 'Invalid Forby version in Cargo.toml.' }
    $bundleName = "Forby-$packageVersion-windows-x64"
    if (-not $OutputName) { $OutputName = "$bundleName-setup.exe" }
    New-Item -ItemType Directory -Force .build, .build/xray, dist | Out-Null
    if (-not $SkipBuild) {
        $resource = Join-Path (Resolve-Path .build).Path "Forby-$packageVersion.res"
        $numbers = $packageVersion.Replace('.', ',') + ',0'
        rc.exe /nologo "/dVERSION_NUMBERS=$numbers" "/dVERSION_TEXT=$packageVersion" "/fo$resource" packaging/windows.rc
        if ($LASTEXITCODE -ne 0) { throw 'Could not compile Windows version information.' }
        cargo rustc --locked --release --target $target --bin forby -- -C "link-arg=$resource"
        if ($LASTEXITCODE -ne 0) { throw 'Cargo build failed.' }
    }
    $binary = (Resolve-Path "$($metadata.target_directory)/$target/release/forby.exe").Path
    $archive = '.build/xray-windows-64.zip'
    $xrayUri = 'https://github.com/XTLS/Xray-core/releases/download/v26.11.9/Xray-windows-64.zip'
    if (-not (Test-Path -LiteralPath $archive)) {
        curl.exe --fail --silent --show-error --location --output $archive $xrayUri
        if ($LASTEXITCODE -ne 0) { throw 'Xray download failed.' }
    }
    $expected = '1262522266337B824F07BEB8E1375786B437683B3890105469088F8E17E0A69D'
    if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $expected) {
        throw 'Xray SHA-256 mismatch.'
    }
    $xrayFiles = @('xray.exe', 'wintun.dll', 'geosite.dat', 'geoip.dat', 'LICENSE', 'LICENSE-Wintun')
    tar.exe -xf $archive -C .build/xray @xrayFiles
    if ($LASTEXITCODE -ne 0) { throw 'Xray extraction failed.' }
    if (-not $MakeNsis) {
        $MakeNsis = (Get-Command makensis.exe -ErrorAction Stop).Source
    }
    if (-not $VCRuntimeDir) {
        $VCRuntimeDir = Join-Path $env:VCToolsRedistDir 'x64/Microsoft.VC143.CRT'
    }
    $runtime = (Resolve-Path $VCRuntimeDir).Path
    $xray = (Resolve-Path '.build/xray').Path
    $out = Join-Path (Resolve-Path dist).Path $OutputName
    $notices = (Join-Path (Resolve-Path .build).Path 'NOTICES.txt')
    @('Forby contains Xray-core and Wintun. Their licenses are in the xray folder.',
        'Xray-core source: https://github.com/XTLS/Xray-core/tree/v26.11.9',
        'Wintun source and notices: https://www.wintun.net/') |
        Set-Content -Encoding UTF8 $notices
    "`nLucide icons (https://lucide.dev/)`n" | Add-Content -Encoding UTF8 $notices
    Get-Content -LiteralPath 'assets/lucide/LICENSE' -Encoding UTF8 | Add-Content -Encoding UTF8 $notices
    "`nTwemoji graphics by Twitter, Inc. and other contributors (https://github.com/jdecked/twemoji/tree/v16.0.1), CC BY 4.0`n" |
        Add-Content -Encoding UTF8 $notices
    Get-Content -LiteralPath 'assets/twemoji/LICENSE-GRAPHICS' -Encoding UTF8 | Add-Content -Encoding UTF8 $notices
    & "$PSScriptRoot/cargo-notices.ps1" -Packages $packages -Path $notices
    $bundle = Join-Path (Resolve-Path dist).Path $bundleName
    New-Item -ItemType Directory -Force "$bundle/xray" | Out-Null
    Copy-Item -LiteralPath $binary -Destination "$bundle/Forby.exe"
    Copy-Item -LiteralPath $notices, "$runtime/vcruntime140.dll" -Destination $bundle
    foreach ($file in $xrayFiles) {
        Copy-Item -LiteralPath "$xray/$file" -Destination "$bundle/xray"
    }
    & $MakeNsis /V3 "/DFORBY_VERSION=$packageVersion" "/DBUNDLE=$bundle" "/DOUTPUT_EXE=$out" packaging/windows.nsi
    if ($LASTEXITCODE -ne 0) { throw 'Installer build failed.' }
    # LZX is transparent to Xray and optional on filesystems without WOF support.
    $compact = Join-Path $env:SystemRoot 'System32/compact.exe'
    if (Test-Path -LiteralPath $compact) {
        & $compact /C /EXE:LZX /I /Q "$bundle\Forby.exe" "$bundle\NOTICES.txt" "$bundle\vcruntime140.dll" `
            "$bundle\xray\xray.exe" "$bundle\xray\wintun.dll" "$bundle\xray\geosite.dat" "$bundle\xray\geoip.dat"
        if ($LASTEXITCODE -ne 0) { Write-Warning 'Portable files could not be compressed on this volume.' }
    }
    Get-FileHash -LiteralPath $out -Algorithm SHA256
} finally {
    Pop-Location
}
