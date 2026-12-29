#requires -Version 7.3
# Build only the selected Git tree. Never package a developer's target directory.
[CmdletBinding()]
param(
    [string] $Revision = 'HEAD',
    [string] $OutputDirectory
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$root = (Get-Location).ProviderPath
if ((git rev-parse --show-toplevel).Replace('/', '\') -ne $root) { throw 'Run from the Git root.' }
if (!$env:KERWHAM_FFMPEG -or ![IO.Path]::IsPathFullyQualified($env:KERWHAM_FFMPEG)) {
    throw 'Set KERWHAM_FFMPEG to the absolute FFmpeg 9.1 full shared SDK root.'
}
$sdk = (Resolve-Path -LiteralPath $env:KERWHAM_FFMPEG).ProviderPath
$tree = git rev-parse --verify --end-of-options "$Revision^{tree}"
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$dumpbin = & $vswhere -latest -products * -find 'VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe' |
    Select-Object -First 1
if (!$dumpbin) { throw 'MSVC x64 dumpbin is required to inspect runtime imports.' }

$target = Join-Path $root 'target\portable'
$out = if ($OutputDirectory) { [IO.Path]::GetFullPath($OutputDirectory, $root) } else { $target }
$base = 'Kerwham-Beta-x64'
$cargo = (git show "${tree}:Cargo.toml") -join [Environment]::NewLine
if ($cargo -cnotmatch '(?m)^\[package\]\r?\nname = "kerwham"\r?\nversion = "(\d+\.\d+\.\d+-beta\.\d+)"\r?$') {
    throw 'Expected a single Kerwham beta version.'
}
$zip = Join-Path $out "Kerwham-$($Matches[1])-x64-$($tree.Substring(0,10)).zip"
if (Test-Path -LiteralPath $zip) { throw 'This tree already has a ZIP. Move it before rebuilding.' }
$work = Join-Path $target ([guid]::NewGuid().ToString('N'))
$src = Join-Path $work 'source'
$stage = Join-Path $work $base
$code = Join-Path $stage 'Kerwham-source.zip'
[void][IO.Directory]::CreateDirectory($stage)

# Reject unexpected file types, links and unreviewed top-level inputs.
$inputs = @(
    'Cargo.toml', 'Cargo.lock', 'LICENSE', 'clippy.toml', 'rust-toolchain.toml', 'build.rs',
    'brand/fonts/OFL.txt', 'brand/fonts/SpaceGrotesk_400Regular.ttf', 'brand/fonts/SpaceGrotesk_700Bold.ttf',
    'templates/beta/START-HERE.txt', 'templates/beta/BUILD.txt', 'tools/New-PortableBeta.ps1',
    'tools/Write-BetaNotices.ps1', 'tools/Test-PortableBeta.ps1',
    'src/encoder/avc_config.h', 'src/encoder/avc_headers.h', 'src/encoder/compact.h',
    'tools/Kerwham.iss', 'tools/Write-SetupIcon.ps1', 'tools/New-WindowsInstaller.ps1',
    'tools/Test-WindowsInstaller.ps1', 'tools/New-ReleaseCandidate.ps1'
)
try {
    $files = git ls-tree -r $tree -- src tests @inputs
    foreach ($file in $files) {
        if ($file -cnotmatch '^100644 blob [0-9a-f]+\t(.+)$') { throw 'Unexpected Git mode.' }
        $name = $Matches[1]
        if ($name -cnotin $inputs -and $name -cnotmatch '^((src|tests)/[a-zA-Z0-9_/]+\.rs|src/mux\.c|src/(wasapi|display)\.cpp)$') {
            throw "Review package input $name."
        }
    }
    # A tree object has no commit date. Do not let wall time or the checkout's
    # line endings change the source ZIP, the compiled sources or the manifest.
    git -c core.autocrlf=false archive --format=zip --mtime=2000-01-01T00:00:00Z --output=$code $tree -- src tests @inputs
    [IO.Compression.ZipFile]::ExtractToDirectory($code, $src)
    foreach ($inputFile in $inputs) {
        if (![IO.File]::Exists((Join-Path $src $inputFile))) { throw "Missing package input $inputFile." }
    }

    function Assert-NoPrivatePaths([string] $Path) {
        $bytes = [IO.File]::ReadAllBytes($Path)
        $text = [Text.Encoding]::UTF8.GetString($bytes)
        foreach ($value in @($root,$env:USERPROFILE,$env:CARGO_HOME,$sdk,$env:TEMP)) {
            if (!$value) { continue }
            foreach ($prefix in $value,$value.Replace('\','/')) {
                $wide = [Text.Encoding]::UTF8.GetString([Text.Encoding]::Unicode.GetBytes($prefix))
                if ($text.Contains($prefix,[StringComparison]::OrdinalIgnoreCase) -or
                    $text.Contains($wide,[StringComparison]::OrdinalIgnoreCase)) {
                    throw "Private path found in $([IO.Path]::GetFileName($Path))."
                }
            }
        }
    }

    Get-ChildItem -LiteralPath $src -File -Recurse | ForEach-Object { Assert-NoPrivatePaths $_.FullName }
    $oldTarget = $env:CARGO_TARGET_DIR
    $oldFlags = $env:CARGO_ENCODED_RUSTFLAGS
    Push-Location -LiteralPath $src
    try {
        $env:CARGO_TARGET_DIR = Join-Path $work 'build'
        $flags = @('-Ctarget-feature=+crt-static','-Clink-arg=/Brepro','-Clink-arg=/PDBALTPATH:%_PDB%',
            '-Cstrip=debuginfo',"--remap-path-prefix=$env:USERPROFILE=/home/builder",
            "--remap-path-prefix=$sdk=/ffmpeg","--remap-path-prefix=$root=/project",
            "--remap-path-prefix=$work=/kerwham")
        if ($env:CARGO_HOME) { $flags += "--remap-path-prefix=$env:CARGO_HOME=/cargo" }
        $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
        & .\tools\Write-BetaNotices.ps1 -Destination (Join-Path $stage 'licenses') -Sdk $sdk
        cargo build --release --offline --locked --bins --features beta-setup --target x86_64-pc-windows-msvc
        $bin = Join-Path $env:CARGO_TARGET_DIR 'x86_64-pc-windows-msvc\release'
        $pins = [regex]::Matches((Get-Content -Raw -LiteralPath .\src\media_tools.rs),
            '"([a-z0-9-]+\.(?:exe|dll))",\s*"([0-9A-F]{64})"')
        if ($pins.Count -ne 9) { throw 'Review media manifest.' }
        foreach ($pin in $pins) {
            $file = Join-Path $bin $pin.Groups[1].Value
            if ((Get-FileHash -LiteralPath $file).Hash -cne $pin.Groups[2].Value) {
                throw 'Unrecognized media runtime.'
            }
        }
        foreach ($name in 'kerwham.exe','kerwham-editor.exe','Kerwham-Setup.exe') {
            $exe = Join-Path $bin $name
            $imports = & $dumpbin /dependents $exe
            if ($imports -match '^\s+(MSVCP|VCRUNTIME|CONCRT)\d+.*\.dll') { throw "Dynamic CRT in $name." }
            if ($name -ne 'kerwham.exe' -and $imports -match '^\s+(av|sw).+-\d+\.dll') {
                throw "Unexpected dependency on FFmpeg in $name."
            }
            [IO.File]::Copy($exe,(Join-Path $stage $name))
        }
        Copy-Item -LiteralPath .\templates\beta\START-HERE.txt -Destination $stage
    } finally {
        Pop-Location
        $env:CARGO_TARGET_DIR = $oldTarget
        $env:CARGO_ENCODED_RUSTFLAGS = $oldFlags
    }

    $paths = [IO.Directory]::GetFiles($stage, '*', [IO.SearchOption]::AllDirectories)
    [Array]::Sort($paths, [StringComparer]::Ordinal)
    $manifest = foreach ($path in $paths) {
        $file = Get-Item -LiteralPath $path
        $name = [IO.Path]::GetRelativePath($stage,$file.FullName).Replace('\','/')
        if ($name -cnotmatch '^(kerwham(-editor)?\.exe|Kerwham-Setup\.exe|Kerwham-source\.zip|START-HERE\.txt|licenses/[a-zA-Z0-9/_\-.]+\.(txt|html))$') {
            throw "Unexpected package file $name."
        }
        if ($file.FullName -ne $code) { Assert-NoPrivatePaths $file.FullName }
        "$( (Get-FileHash -LiteralPath $file.FullName).Hash )  $name"
    }
    [IO.File]::WriteAllLines((Join-Path $stage 'SHA256SUMS.txt'),[string[]]$manifest)
    $partial = Join-Path $work 'beta.zip'
    $archive = [IO.Compression.ZipFile]::Open($partial, [IO.Compression.ZipArchiveMode]::Create)
    try {
        foreach ($path in $paths + (Join-Path $stage 'SHA256SUMS.txt')) {
            $name = [IO.Path]::GetRelativePath($work,$path).Replace('\','/')
            $entry = $archive.CreateEntry($name, [IO.Compression.CompressionLevel]::Optimal)
            $entry.LastWriteTime = [DateTimeOffset]::new(2000,1,1,0,0,0,[TimeSpan]::Zero)
            $entry.ExternalAttributes = 0
            $source = [IO.File]::OpenRead($path)
            try {
                $sink = $entry.Open()
                try { $source.CopyTo($sink) } finally { $sink.Dispose() }
            } finally { $source.Dispose() }
        }
    } finally { $archive.Dispose() }
    [void][IO.Directory]::CreateDirectory($out)
    [IO.File]::Move($partial,$zip)
    Get-FileHash -LiteralPath $zip
} finally {
    $resolved = (Resolve-Path -LiteralPath $work).ProviderPath
    if ($resolved -ne $work -or [IO.Path]::GetDirectoryName($resolved) -ne $target -or
        [IO.Path]::GetFileName($resolved) -cnotmatch '^[0-9a-f]{32}$' -or
        (Get-Item -LiteralPath $resolved).Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) {
        throw 'Unexpected portable build folder.'
    }
    Remove-Item -LiteralPath $resolved -Recurse -Force
}
