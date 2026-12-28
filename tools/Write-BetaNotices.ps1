#requires -Version 7.0
# Collect published notices only. Never serialize Cargo's local paths or authors.
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string] $Destination,
    [Parameter(Mandatory)] [string] $Sdk
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = (Get-Location).ProviderPath
$out = [IO.Path]::GetFullPath($Destination, $root)
if (Test-Path -LiteralPath $out) { throw 'Use a new directory for license notices.' }
if (![IO.Path]::IsPathFullyQualified($Sdk)) { throw 'Supply the absolute FFmpeg SDK root.' }

# Only the reviewed native build's notices belong with its executables.
$sdkNotices = @{
    'LICENSE'    = '8CEB4B9EE5ADEDDE47B31E975C1D90C73AD27B6B165A1DCD80C7C545EB65B903'
    'README.txt' = 'CF9F0C63290CC6F24D59C5B9C77CA8B72DDD9F97A5BAB920DE4CCA1CFEC6BE0D'
}
foreach ($name in $sdkNotices.Keys) {
    if ((Get-FileHash -LiteralPath (Join-Path $Sdk $name) -Algorithm SHA256).Hash -ne $sdkNotices[$name]) {
        throw "Unrecognized FFmpeg $name. Review the SDK before packaging."
    }
}

$json = cargo metadata --locked --offline --format-version 1
if ($LASTEXITCODE) { throw 'Cannot inventory locked dependencies offline.' }
$graph = ($json -join [Environment]::NewLine) | ConvertFrom-Json -Depth 100
$project = $graph.packages | Where-Object { $_.id -eq $graph.resolve.root }
if ($project.name -ne 'kerwham' -or $project.license -ne 'MIT' -or
    $project.manifest_path -ne (Join-Path $root 'Cargo.toml')) {
    throw 'Run from the reviewed Kerwham project root.'
}
$rust = rustc --version
if ($LASTEXITCODE -or $rust -notmatch '^rustc \d+\.\d+\.\d+ \([0-9a-f]+ [\d-]+\)$') {
    throw 'Cannot identify the Rust release.'
}
$sysroot = rustc --print sysroot
if ($LASTEXITCODE) { throw 'Cannot locate Rust notices.' }
$rustDocs = Join-Path $sysroot 'share\doc\rust'

$index = [Collections.Generic.List[string]]::new()
$index.Add(@"
Kerwham $($project.version) for Windows x64

Kerwham-MIT.txt covers the original Kerwham source.
SpaceGrotesk-OFL.txt covers the embedded Space Grotesk fonts.

FFmpeg 9.1 full shared from www.gyan.dev
FFmpeg-GPLv3.txt contains the supplier's license.
FFmpeg-README.txt identifies the upstream revision, configuration and external libraries.

Rust standard library supplied with $rust
Rust/COPYRIGHT-library.html lists upstream copyright notices and exceptions.
The accompanying text files come from the same Rust toolchain.

Cargo dependencies, including proc macros and build tools
Cargo-licenses.txt groups their license texts by package and version.
"@)

# Include every declared license option. Changes to a crate's notice files
# require review before the next package can use them.
$texts = [Text.StringBuilder]::new()
$packages = $graph.packages | Where-Object { $_.id -ne $project.id } | Sort-Object name,version
foreach ($package in $packages) {
    $id = "$($package.name) $($package.version)"
    if ($package.source -ne 'registry+https://github.com/rust-lang/crates.io-index' -or
        $package.license -notin 'MIT OR Apache-2.0','(MIT OR Apache-2.0) AND Unicode-3.0') {
        throw "Review licensing for $id."
    }
    $crate = Split-Path -LiteralPath $package.manifest_path
    $files = @(Get-ChildItem -LiteralPath $crate -File |
        Where-Object { $_.Name -match '^(LICENSE|NOTICE|COPYING|COPYRIGHT)' } | Sort-Object Name)
    $expected = 'LICENSE-APACHE(-2\.0)?,LICENSE-MIT'
    if ($package.license -match 'Unicode') { $expected += ',LICENSE-UNICODE' }
    if (($files.Name -join ',') -notmatch "^$expected$") { throw "Review notice files for $id." }
    $index.Add("$id    $($package.license)")
    [void]$texts.AppendLine("=== $id    $($package.license) ===")
    [void]$texts.AppendLine("https://crates.io/crates/$($package.name)/$($package.version)")
    foreach ($file in $files) {
        if ($file.Length -eq 0 -or $file.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "Invalid license file for $id."
        }
        [void]$texts.AppendLine().AppendLine($file.Name).AppendLine()
        [void]$texts.AppendLine([IO.File]::ReadAllText($file.FullName))
    }
}

$rustOut = Join-Path $out 'Rust'
[void][IO.Directory]::CreateDirectory($rustOut)
foreach ($license in 'MIT','Apache-2.0','BSD-2-Clause','LLVM-exception','Unicode-3.0') {
    [IO.File]::Copy((Join-Path $rustDocs "licenses\$license.txt"), (Join-Path $rustOut "$license.txt"))
}
[IO.File]::Copy((Join-Path $rustDocs 'COPYRIGHT-library.html'), (Join-Path $rustOut 'COPYRIGHT-library.html'))
[IO.File]::Copy((Join-Path $Sdk 'LICENSE'), (Join-Path $out 'FFmpeg-GPLv3.txt'))
[IO.File]::Copy((Join-Path $Sdk 'README.txt'), (Join-Path $out 'FFmpeg-README.txt'))
[IO.File]::Copy((Join-Path $root 'LICENSE'), (Join-Path $out 'Kerwham-MIT.txt'))
[IO.File]::Copy((Join-Path $root 'brand\fonts\OFL.txt'), (Join-Path $out 'SpaceGrotesk-OFL.txt'))
[IO.File]::WriteAllText((Join-Path $out 'Cargo-licenses.txt'), $texts.ToString())
[IO.File]::WriteAllLines((Join-Path $out 'INDEX.txt'), $index)
