#requires -Version 7.3
# Offline rehearsal only. No signing, publication, installation on this account
# or changes to real settings. Use the scripts and reviewed inputs from one tree.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string] $Archive,
    [Parameter(Mandatory)][string] $Compiler,
    [string] $Revision = 'HEAD'
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$root = (Get-Location).ProviderPath
if ((git rev-parse --show-toplevel).Replace('/', '\') -ne $root) { throw 'Run from the Git root.' }
$tree = git rev-parse --verify --end-of-options "$Revision^{tree}"
$vendor = (Resolve-Path -LiteralPath $Archive).ProviderPath
$iscc = (Resolve-Path -LiteralPath $Compiler).ProviderPath
if ((Get-FileHash -LiteralPath $vendor).Hash -ne '6BC6F09CD4379ED914489728044C1E0115861A9D47F7A1C07D71B8BEC02708D7') {
    throw 'Unexpected FFmpeg 9.1 full shared archive.'
}
if ((& $iscc --version) -ne '7.1.1') { throw 'Use Inno Setup 7.1.1 x64.' }
$cargo = (git show "${tree}:Cargo.toml") -join [Environment]::NewLine
if ($cargo -cnotmatch '(?m)^\[package\]\r?\nname = "kerwham"\r?\nversion = "(\d+\.\d+\.\d+-beta\.\d+)"\r?$') {
    throw 'Expected a beta version.'
}
$version = $Matches[1]
$target = Join-Path $root 'target\candidates'
$final = Join-Path $target "Kerwham-$version-$($tree.Substring(0,10))"
if (Test-Path -LiteralPath $final) { throw 'A candidate for this tree already exists.' }
$work = Join-Path $target ([guid]::NewGuid().ToString('N'))
$tools = Join-Path $work 'tools'
$out = Join-Path $work 'candidate'
$null = New-Item -ItemType Directory -Path $work
try {
    # Run the exact packaging and test code for this revision. The isolated
    # installer and all disposable outputs stay outside the candidate folder.
    $tar = Join-Path $work 'scripts.tar'
    git archive --format=tar --output=$tar $tree -- tools
    tar -xf $tar -C $work
    $first = & "$tools\New-PortableBeta.ps1" -Revision $tree -OutputDirectory $out
    $second = & "$tools\New-PortableBeta.ps1" -Revision $tree -OutputDirectory (Join-Path $work 'rebuild')
    if (!$first.Hash -or $first.Hash -cne $second.Hash) {
        throw "Portable rebuild differs: $($first.Hash) / $($second.Hash)."
    }
    & "$tools\Test-PortableBeta.ps1" -Zip $first.Path -Archive $vendor -Video | Out-Host
    $settings = @{ Zip=$first.Path; ExpectedSha256=$first.Hash; Compiler=$iscc }
    $trial = & "$tools\New-WindowsInstaller.ps1" @settings -IsolatedTest
    & "$tools\Test-WindowsInstaller.ps1" -Installer $trial.Path -ExpectedSha256 $trial.Hash -Archive $vendor -Zip $first.Path | Out-Host
    $installer = & "$tools\New-WindowsInstaller.ps1" @settings -OutputDirectory $out
    $manifest = foreach ($item in $first,$installer) {
        if ((Get-FileHash -LiteralPath $item.Path).Hash -cne $item.Hash) { throw 'Output changed during rehearsal.' }
        "$($item.Hash)  $([IO.Path]::GetFileName($item.Path))"
    }
    [IO.File]::WriteAllLines((Join-Path $out 'SHA256SUMS.txt'),[string[]]$manifest)
    [IO.File]::WriteAllLines((Join-Path $out 'CANDIDATE.txt'),[string[]]@(
        "Kerwham $version for Windows 11 x64", "Git tree $tree",
        'Unsigned local candidate. Distribution pending review.',
        'Two matching portable builds. Installer tested in isolated mode only.'
    ))
    [IO.Directory]::Move($out, $final)
    Get-FileHash -LiteralPath (Join-Path $final ([IO.Path]::GetFileName($first.Path))), (Join-Path $final 'KerwhamSetup.exe')
} finally {
    $resolved = (Resolve-Path -LiteralPath $work).ProviderPath
    if ($resolved -ne $work -or [IO.Path]::GetDirectoryName($resolved) -ne $target -or
        [IO.Path]::GetFileName($resolved) -cnotmatch '^[0-9a-f]{32}$' -or
        (Get-Item -LiteralPath $resolved).Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) {
        throw 'Unexpected release working folder.'
    }
    Remove-Item -LiteralPath $resolved -Recurse -Force
}
