#requires -Version 7.0
# Only run a locally built, trusted beta. Its manifest checks integrity, not provenance.
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string] $Zip,
    [Parameter(Mandatory)] [string] $Archive,
    [switch] $Video
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$target = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\target'))
$scratch = Join-Path $target "Portable β $([guid]::NewGuid().ToString('N'))"
$bin = Join-Path $scratch 'Kerwham-Beta-x64'
$work = Join-Path $scratch 'Other folder'
$editor = 'kerwham-editor.exe'
$setup = 'Kerwham-Setup.exe'

# Use absolute paths, wait for GUI binaries too, and never inherit a developer
# SDK, personal profile or test override. The caller's environment stays intact.
function Invoke-BetaProgram([string]$Name, [string[]]$Options, [int]$ExpectedCode = 0) {
    $start = [Diagnostics.ProcessStartInfo]::new((Join-Path $bin $Name))
    $start.WorkingDirectory = $work
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.Environment.Clear()
    $start.Environment['SystemRoot'] = $start.Environment['WINDIR'] = $env:SystemRoot
    $start.Environment['PATH'] = Join-Path $env:SystemRoot 'System32'
    foreach ($key in 'TEMP','TMP','APPDATA','LOCALAPPDATA','USERPROFILE') {
        $start.Environment[$key] = $work
    }
    foreach ($arg in $Options) { $start.ArgumentList.Add($arg) }
    $start.RedirectStandardOutput = $start.RedirectStandardError = $true
    $process = [Diagnostics.Process]::Start($start)
    try {
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (!$process.WaitForExit(180000)) {
            $process.Kill($true)
            $process.WaitForExit()
            throw "$Name timed out."
        }
        if ($process.ExitCode -ne $ExpectedCode) {
            throw "$Name $Options returned $($process.ExitCode), expected $ExpectedCode. $($stderr.Result)"
        }
        return $stdout.Result
    } finally { $process.Dispose() }
}

function Test-BetaContents {
    if (@(Get-ChildItem -LiteralPath $scratch -Force).Count -ne 1) { throw 'Unexpected ZIP root.' }
    $required = 'kerwham.exe',$editor,$setup,'START-HERE.txt','Kerwham-source.zip'
    $files = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
    foreach ($file in Get-ChildItem -LiteralPath $bin -Recurse -Force -File) {
        $name = [IO.Path]::GetRelativePath($bin, $file.FullName).Replace('\','/')
        if ($name -ceq 'SHA256SUMS.txt') { continue }
        if ($name -cnotin $required -and $name -notmatch '^licenses/.+\.(txt|html)$') {
            throw "Unexpected file in beta ZIP ($name)."
        }
        $files.Add($name, (Get-FileHash -LiteralPath $file.FullName).Hash)
    }
    foreach ($name in $required + 'licenses/INDEX.txt') {
        if ($name -notin $files.Keys) { throw "Missing $name." }
    }
    foreach ($line in Get-Content -LiteralPath (Join-Path $bin 'SHA256SUMS.txt')) {
        if ($line -cnotmatch '^([0-9A-F]{64})  (.+)$' -or !$files.ContainsKey($Matches[2]) -or
            $files[$Matches[2]] -cne $Matches[1]) { throw "Invalid manifest entry ($line)." }
        [void]$files.Remove($Matches[2])
    }
    if ($files.Count) { throw 'Incomplete beta manifest.' }
}

function Test-BetaFixture([string]$Name, [string]$Codecs) {
    $json = Invoke-BetaProgram 'ffprobe.exe' @('-v','error','-show_entries','stream=codec_name,codec_type,nb_frames','-of','json',$Name)
    $streams = ($json | ConvertFrom-Json).streams
    $actual = foreach ($stream in $streams) {
        if ([int]$stream.nb_frames -lt 1) { throw "Empty stream in $Name." }
        "$($stream.codec_type)/$($stream.codec_name)"
    }
    if (($actual -join ' ') -cne $Codecs) { throw "Wrong tracks in $Name ($actual)." }
    $null = Invoke-BetaProgram 'ffmpeg.exe' @('-nostdin','-v','error','-xerror','-err_detect','explode','-i',$Name,'-map','0','-f','null','-')
}

$null = New-Item -ItemType Directory -Path $scratch
try {
    [IO.Compression.ZipFile]::ExtractToDirectory((Get-Item -LiteralPath $Zip).FullName, $scratch)
    Test-BetaContents
    $null = New-Item -ItemType Directory -Path $work
    $null = Invoke-BetaProgram $editor '--check-runtime' 1
    $local = Join-Path $bin 'ffmpeg-9.1-full_build-shared.7z'
    [IO.File]::WriteAllText($local, 'corrupt')
    $null = Invoke-BetaProgram $setup '--offline' 1
    if (Get-ChildItem -LiteralPath $bin -Filter '*.dll') { throw 'Corrupt archive installed files.' }
    Copy-Item -LiteralPath $Archive -Destination $local -Force
    $null = Invoke-BetaProgram $setup '--offline'
    $probe = Join-Path $bin 'ffprobe.exe'
    $hash = (Get-FileHash -LiteralPath $probe).Hash
    Remove-Item -LiteralPath $probe
    $null = Invoke-BetaProgram $setup '--offline'
    if ((Get-FileHash -LiteralPath $probe).Hash -ne $hash) { throw 'Partial recovery failed.' }
    Remove-Item -LiteralPath $local
    $null = Invoke-BetaProgram $setup '--offline'
    $null = Invoke-BetaProgram $editor '--check-runtime'

    $original = [IO.File]::ReadAllBytes($probe)
    [IO.File]::AppendAllText($probe, 'tampered')
    $null = Invoke-BetaProgram $editor '--check-runtime' 1
    $null = Invoke-BetaProgram $setup '--offline' 1
    [IO.File]::WriteAllBytes($probe, $original)
    Remove-Item -LiteralPath (Join-Path $bin $editor)
    $mode = if ($Video) { '--m0b' } else { '--m0b-audio' }
    $null = Invoke-BetaProgram 'kerwham.exe' $mode
    foreach ($suffix in 'Early','Short','Game','Microphone','Discord') {
        Test-BetaFixture "Kerwham-M0b-$suffix.m4a" 'audio/aac'
    }
    if ($Video) {
        foreach ($mask in 0..7) {
            $count = [Convert]::ToString($mask, 2).Replace('0','').Length
            Test-BetaFixture "Kerwham-M0b-$mask.mp4" ('video/h264' + (' audio/aac' * $count))
        }
    }
    "Portable beta passed offline setup, runtime integrity and full $mode fixture decode."
} finally {
    $path = (Resolve-Path -LiteralPath $scratch).ProviderPath
    if ($path -ne $scratch -or [IO.Path]::GetDirectoryName($path) -ne $target) { throw 'Unsafe cleanup path.' }
    Remove-Item -LiteralPath $path -Recurse -Force
}
