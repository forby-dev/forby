param(
    [string]$SdkDir = $env:ANDROID_HOME,
    [string]$NdkDir,
    [string]$RustSysroot
)

$ErrorActionPreference = 'Stop'
$buildEnvironment = @{}
$stage = $null
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    if (-not $SdkDir) { $SdkDir = $env:ANDROID_SDK_ROOT }
    if (-not $SdkDir) { throw 'Set ANDROID_HOME or pass -SdkDir.' }
    if (-not $NdkDir) { $NdkDir = Join-Path $SdkDir 'ndk/28.2.13676358' }

    $sdk = (Resolve-Path -LiteralPath $SdkDir).Path
    $ndk = (Resolve-Path -LiteralPath $NdkDir).Path
    $tools = Join-Path $sdk 'build-tools/36.0.0'
    $androidJar = (Resolve-Path -LiteralPath (Join-Path $sdk 'platforms/android-36/android.jar')).Path
    $llvm = Join-Path $ndk 'toolchains/llvm/prebuilt/windows-x86_64/bin'
    $target = 'aarch64-linux-android'
    $minApi = 26
    $metadata = cargo metadata --locked --format-version 1 --filter-platform $target
    if ($LASTEXITCODE -ne 0) { throw 'Could not read Cargo metadata.' }
    $packages = ($metadata | ConvertFrom-Json).packages
    $version = ($packages | Where-Object { $_.name -eq 'forby' }).version
    if ($version -notmatch '^(\d+)\.(\d{1,3})\.(\d{1,3})$') { throw 'Invalid Forby version for Android.' }
    $versionCode = [int]$Matches[1] * 1000000 + [int]$Matches[2] * 1000 + [int]$Matches[3]
    $xrayVersion = '26.11.9'
    $build = (New-Item -ItemType Directory -Force .build/android).FullName
    $archive = Join-Path $build "Xray-android-arm64-v8a-$xrayVersion.zip"
    $out = Join-Path (New-Item -ItemType Directory -Force dist).FullName "Forby-$version-android-arm64.apk"

    function Invoke-BuildTool([string]$Tool, [string[]]$Arguments) {
        & $Tool @Arguments
        if ($LASTEXITCODE -ne 0) { throw "$Tool failed with code $LASTEXITCODE." }
    }

    if (-not (Test-Path -LiteralPath $archive)) {
        $uri = "https://github.com/XTLS/Xray-core/releases/download/v$xrayVersion/Xray-android-arm64-v8a.zip"
        Invoke-BuildTool curl.exe @('--fail', '--silent', '--show-error', '--location', '--output', $archive, $uri)
    }
    $expected = 'EDCEFC25B9B3195B11E18624C8269A969D6AABC39C6298A9A5AB29DE15D46F3B'
    if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $expected) {
        throw 'Xray SHA-256 mismatch.'
    }

    $flags = @('-C', "link-arg=--target=$target$minApi", '-C', 'link-arg=-Wl,-z,max-page-size=16384')
    if ($RustSysroot) { $flags += @('--sysroot', (Resolve-Path -LiteralPath $RustSysroot).Path) }
    $buildVariables = @{
        'CC_aarch64_linux_android' = Join-Path $llvm "$target$minApi-clang.cmd"
        'AR_aarch64_linux_android' = Join-Path $llvm 'llvm-ar.exe'
        'CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER' = Join-Path $llvm 'clang.exe'
        'CARGO_ENCODED_RUSTFLAGS' = $flags -join [char]31
    }
    foreach ($variable in $buildVariables.Keys) {
        $buildEnvironment[$variable] = [Environment]::GetEnvironmentVariable($variable, 'Process')
        [Environment]::SetEnvironmentVariable($variable, $buildVariables[$variable], 'Process')
    }
    Invoke-BuildTool cargo.exe @('rustc', '--release', '--locked', '--lib', '--target', $target, '--crate-type', 'cdylib')

    $stage = (New-Item -ItemType Directory -Force (Join-Path $build ('apk-' + [guid]::NewGuid()))).FullName
    foreach ($directory in @('assets', 'classes', 'gen', 'xray', 'lib/arm64-v8a')) {
        New-Item -ItemType Directory -Force (Join-Path $stage $directory) | Out-Null
    }
    Invoke-BuildTool tar.exe @('-xf', $archive, '-C', "$stage/xray")
    Copy-Item -LiteralPath "$stage/xray/xray" -Destination "$stage/lib/arm64-v8a/libxray_exec.so"
    Copy-Item -LiteralPath "target/$target/release/libforby.so" -Destination "$stage/lib/arm64-v8a"
    Copy-Item -LiteralPath "$stage/xray/geoip.dat","$stage/xray/geosite.dat" -Destination "$stage/assets"
    Copy-Item -LiteralPath "$stage/xray/LICENSE" -Destination "$stage/assets/Xray-LICENSE"
    $notices = "$stage/assets/NOTICES.txt"
    "Forby includes Xray-core: https://github.com/XTLS/Xray-core/tree/v$xrayVersion" |
        Set-Content -Encoding UTF8 $notices
    & "$PSScriptRoot/cargo-notices.ps1" -Packages $packages -Path $notices

    $resources = "$stage/resources.zip"
    $unsigned = "$stage/unsigned.apk"
    $aligned = "$stage/aligned.apk"
    Invoke-BuildTool "$tools/aapt2.exe" @('compile', '--dir', 'android/res', '-o', $resources)
    Invoke-BuildTool "$tools/aapt2.exe" @('link', '-I', $androidJar, '--manifest', 'android/AndroidManifest.xml',
        '--min-sdk-version', "$minApi", '--target-sdk-version', '36', '--version-name', $version,
        '--version-code', "$versionCode", '--java', "$stage/gen", '-A', "$stage/assets", '-o', $unsigned, $resources)
    $sources = (Get-ChildItem -Path 'android/java',"$stage/gen" -Recurse -Filter *.java -File).FullName
    Invoke-BuildTool javac.exe (@('-encoding', 'UTF-8', '--release', '11', '-classpath', $androidJar,
        '-d', "$stage/classes") + $sources)
    Invoke-BuildTool jar.exe @('--create', '--file', "$stage/classes.jar", '-C', "$stage/classes", '.')
    Invoke-BuildTool "$tools/d8.bat" @('--release', '--min-api', "$minApi", '--lib', $androidJar,
        '--output', $stage, "$stage/classes.jar")
    Invoke-BuildTool jar.exe @('--update', '--file', $unsigned, '--no-manifest', '-C', $stage, 'classes.dex',
        '-C', $stage, 'lib')
    Invoke-BuildTool "$tools/zipalign.exe" @('-f', '-P', '16', '4', $unsigned, $aligned)

    $keystore = Join-Path $build 'sideload.p12'
    if (-not (Test-Path -LiteralPath $keystore)) {
        Invoke-BuildTool keytool.exe @('-genkeypair', '-keystore', $keystore, '-storetype', 'PKCS12',
            '-storepass', 'android', '-alias', 'forby-sideload', '-keyalg', 'RSA', '-keysize', '2048',
            '-validity', '10000', '-dname', 'CN=Forby sideload')
    }
    Invoke-BuildTool "$tools/apksigner.bat" @('sign', '--ks', $keystore, '--ks-pass', 'pass:android',
        '--ks-key-alias', 'forby-sideload', '--v4-signing-enabled', 'false', '--out', $out, $aligned)
    Invoke-BuildTool "$tools/apksigner.bat" @('verify', '--verbose', $out)
    Invoke-BuildTool "$tools/zipalign.exe" @('-c', '-P', '16', '4', $out)
    Get-FileHash -LiteralPath $out -Algorithm SHA256
} finally {
    foreach ($variable in $buildEnvironment.Keys) {
        [Environment]::SetEnvironmentVariable($variable, $buildEnvironment[$variable], 'Process')
    }
    if ($stage -and (Test-Path -LiteralPath $stage)) {
        $resolvedStage = (Resolve-Path -LiteralPath $stage).Path
        $buildPrefix = $build.TrimEnd('\') + '\'
        if ($resolvedStage.StartsWith($buildPrefix, [StringComparison]::OrdinalIgnoreCase)) {
            Remove-Item -LiteralPath $resolvedStage -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
    Pop-Location
}
