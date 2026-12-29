#requires -Version 7.3
# Wrap the exact, already tested beta. Build in isolation, without installing it.
# Use Inno Setup 7.1.1 x64 and a trusted SHA-256 from the portable beta test.
# .\tools\New-WindowsInstaller.ps1 -Zip $beta.Path -ExpectedSha256 $beta.Hash -Compiler $iscc
# The default output is target\installer\KerwhamSetup.exe. For local testing only,
# -IsolatedTest redirects the destination and shortcut beside the test EXE
# and skips real app registration, sign-in cleanup and the live tray check.
# Test on an empty destination. Uninstall the previous beta before reinstalling.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string] $Zip,
    [Parameter(Mandatory)][ValidatePattern('^[0-9A-Fa-f]{64}$')][string] $ExpectedSha256,
    [Parameter(Mandatory)][string] $Compiler,
    [string] $OutputDirectory,
    [switch] $IsolatedTest
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$zipFile = (Get-Item -LiteralPath $Zip).FullName
$iscc = (Get-Item -LiteralPath $Compiler).FullName

$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$output = if ($OutputDirectory) {
    [IO.Path]::GetFullPath($OutputDirectory, (Get-Location).ProviderPath)
} else { Join-Path $root 'target\installer' }
$base = 'KerwhamSetup.exe'
if ($IsolatedTest) {
    $output = Join-Path $output "Test β $([guid]::NewGuid().ToString('N'))"
    $base = 'KerwhamTestSetup.exe'
}
$destination = Join-Path $output $base
if (Test-Path -LiteralPath $destination) { throw 'Move the previous installer before building.' }
$work = Join-Path $root "target\installer-build-$([guid]::NewGuid().ToString('N'))"
$null = New-Item -ItemType Directory -Path $work
try {
    # Keep the same read lease from verification through extraction.
    $stream = [IO.File]::OpenRead($zipFile)
    try {
        if ((Get-FileHash -InputStream $stream -Algorithm SHA256).Hash -ne $ExpectedSha256) {
            throw 'Wrong portable beta.'
        }
        $stream.Position = 0
        $archive = [IO.Compression.ZipArchive]::new($stream)
        try {
            [IO.Compression.ZipFileExtensions]::ExtractToDirectory($archive, $work)
        } finally { $archive.Dispose() }
    } finally { $stream.Dispose() }
    if ((& $iscc --version) -ne '7.1.1') { throw 'Use the reviewed Inno Setup 7.1.1 compiler.' }
    $payload = Join-Path $work 'payload'
    Rename-Item -LiteralPath (Join-Path $work 'Kerwham-Beta-x64') -NewName 'payload'
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'Kerwham.iss') -Destination $work
    & (Join-Path $PSScriptRoot 'Write-SetupIcon.ps1') -Destination (Join-Path $work 'Kerwham.ico')

    # Use the pinned tools from the beta's source, without requiring a local SDK.
    # Inno needs explicit sizes because the external files arrive after startup.
    $sizes = @{
        'avcodec-63.dll'=101891072; 'avdevice-63.dll'=7315456; 'avfilter-12.dll'=103058432
        'avformat-63.dll'=26705920; 'avutil-61.dll'=3195392; 'swresample-7.dll'=562688
        'swscale-10.dll'=2513408; 'ffmpeg.exe'=666624; 'ffprobe.exe'=275968
    }
    $sources = [IO.Compression.ZipFile]::OpenRead((Join-Path $payload 'Kerwham-source.zip'))
    try {
        # Don't wrap an older ZIP with a different revision of the installer.
        foreach ($script in 'Kerwham.iss','Write-SetupIcon.ps1','New-WindowsInstaller.ps1') {
            $entry = $sources.GetEntry("tools/$script")
            if (!$entry) { throw "Missing installer source $script." }
            $reader = [IO.StreamReader]::new($entry.Open())
            try { $packed = $reader.ReadToEnd() } finally { $reader.Dispose() }
            $current = [IO.File]::ReadAllText((Join-Path $PSScriptRoot $script))
            if ($packed.ReplaceLineEndings() -cne $current.ReplaceLineEndings()) {
                throw "Installer source differs from the portable build ($script)."
            }
        }
        $reader = [IO.StreamReader]::new($sources.GetEntry('Cargo.toml').Open())
        try { $cargo = $reader.ReadToEnd() } finally { $reader.Dispose() }
        if ($cargo -cnotmatch '(?m)^version = "((\d+\.\d+\.\d+)-beta\.(\d+))"\r?$') {
            throw 'Expected a versioned beta package.'
        }
        $release = $Matches[1]
        $fileVersion = "$($Matches[2]).$($Matches[3])"
        $reader = [IO.StreamReader]::new($sources.GetEntry('src/media_tools.rs').Open())
        try { $pins = $reader.ReadToEnd() } finally { $reader.Dispose() }
    } finally { $sources.Dispose() }
    $entries = foreach ($pin in [regex]::Matches($pins, '"([a-z0-9-]+\.(?:exe|dll))",\s*"([0-9A-F]{64})"')) {
        $name = $pin.Groups[1].Value
        if (!$sizes.ContainsKey($name)) { throw "Unrecognized dependency $name." }
        'Source: "{{tmp}}\{0}"; DestDir: "{{app}}"; ExternalSize: {1}; Hash: "{2}"; Flags: external ignoreversion' -f $name,$sizes[$name],$pin.Groups[2].Value
        $sizes.Remove($name)
    }
    if ($sizes.Count) { throw 'Incomplete media pins.' }
    [IO.File]::WriteAllLines((Join-Path $work 'media.iss'),[string[]]$entries)
    $options = @('--quiet','--no-ide-signtools',"--output-dir=$work",
        "--define=ReleaseVersion=$release","--define=FileVersion=$fileVersion")
    if ($IsolatedTest) { $options += '--define=IsolatedTest=1' }
    & $iscc @options (Join-Path $work 'Kerwham.iss')
    # Inno reserves fixed-width version fields and pads with spaces.
    if ([Diagnostics.FileVersionInfo]::GetVersionInfo((Join-Path $work $base)).ProductVersion.TrimEnd(' ') -cne $release) {
        throw 'Installer version differs from package.'
    }
    [void][IO.Directory]::CreateDirectory($output)
    [IO.File]::Move((Join-Path $work $base),$destination)
    Get-FileHash -LiteralPath $destination
} finally {
    $path = (Resolve-Path -LiteralPath $work).ProviderPath
    if ($path -ne $work -or [IO.Path]::GetDirectoryName($path) -ne (Join-Path $root 'target') -or
        [IO.Path]::GetFileName($path) -notmatch '^installer-build-[0-9a-f]{32}$') { throw 'Unsafe build path.' }
    Remove-Item -LiteralPath $path -Recurse -Force
}
