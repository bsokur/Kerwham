#requires -Version 7.0
# Run -Play in a separate console, select this window only, then close with Q.
[CmdletBinding()]
param(
    [Parameter(Mandatory, ParameterSetName='Player')] [switch] $Play,
    [Parameter(Mandatory, ParameterSetName='Inspect', Position=0)] [string] $Path
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$bin = Join-Path $env:KERWHAM_FFMPEG 'bin'

# Frame n modulo 65536, least significant bit on the left. Testsrc2 supplies
# moving non-sensitive content. The counter describes source frames, not QPC.
$graph = 'testsrc2=size=1920x1080:rate=60,drawbox=x=64:y=96:w=1024:h=64:color=black:t=fill'
foreach ($bit in 0..15) {
    $x = 64 + 64 * $bit
    $mask = 1 -shl $bit
    $graph += ",drawbox=x=${x}:y=96:w=64:h=64:color=white:t=fill:enable='bitand(n,$mask)'"
}
if ($Play) {
    $player = [Diagnostics.ProcessStartInfo]::new((Join-Path $bin 'ffplay.exe'))
    $player.UseShellExecute = $false
    $player.Environment['SDL_RENDER_VSYNC'] = '1'
    $player.Environment['SDL_RENDER_DRIVER'] = 'direct3d11'
    $options = @('-hide_banner','-loglevel','error','-sync','video','-noframedrop','-an',
        '-noborder','-window_title','Kerwham-M0-motion','-x','1920','-y','1080',
        '-left','0','-top','0','-f','lavfi','-i',$graph)
    foreach ($arg in $options) { $player.ArgumentList.Add($arg) }
    $process=[Diagnostics.Process]::Start($player)
    try {
        $process.WaitForExit()
        if ($process.ExitCode -ne 0) { throw 'The motion fixture stopped with an error.' }
    } finally {
        $process.Dispose()
    }
    return
}

# Read raw bytes through a binary stream on every PowerShell 7 version.
$start = [Diagnostics.ProcessStartInfo]::new((Join-Path $bin 'ffmpeg.exe'))
$start.UseShellExecute = $false
$start.RedirectStandardOutput = $true
$start.CreateNoWindow = $true
$source = @('-protocol_whitelist','file','-f','mov','-i',(Get-Item -LiteralPath $Path).FullName)
$filters = 'crop=1024:64:64:96,scale=16:1:flags=area,format=gray'
$arguments = @('-nostdin','-v','error','-xerror','-err_detect','explode') + $source +
    @('-map','0:v:0','-vf',$filters,'-fps_mode','passthrough','-f','rawvideo','pipe:1')
foreach ($arg in $arguments) { $start.ArgumentList.Add($arg) }
$decoder = [Diagnostics.Process]::Start($start)
$reader = [IO.BinaryReader]::new($decoder.StandardOutput.BaseStream)
try {
    $frames = $missed = $duplicates = $gaps = $maxMissed = $first = $previous = 0
    while ($true) {
        $bytes = $reader.ReadBytes(16)
        if (!$bytes.Length) { break }
        if ($bytes.Length -ne 16 -or $frames -ge 65536) { throw 'Invalid marker stream.' }
        $id = 0
        foreach ($bit in 0..15) {
            $luma = $bytes[$bit]
            if ($luma -gt 64 -and $luma -lt 192) { throw "Ambiguous marker at frame $frames." }
            if ($luma -ge 192) { $id += 1 -shl $bit }
        }
        if (!$frames) {
            $first = $id
        } else {
            $delta = ($id - $previous) -band 65535
            if (!$delta) { $duplicates++ }
            if ($delta -gt 32767) { throw "Reversed frame IDs at frame $frames." }
            if ($delta -gt 1) {
                $gaps++
                $missed += $delta - 1
                $maxMissed = [Math]::Max($maxMissed, $delta - 1)
            }
        }
        $previous = $id
        $frames++
    }
    $decoder.WaitForExit()
    if ($decoder.ExitCode -ne 0 -or $frames -lt 2 -or $duplicates -eq $frames - 1) {
        throw 'No valid moving frame sequence.'
    }
    [pscustomobject]@{
        DecodedFrames = $frames
        FirstId = $first
        LastId = $previous
        SourceFrameSpan = $frames + $missed - $duplicates
        MissingIds = $missed
        Duplicates = $duplicates
        GapCount = $gaps
        LargestMissingRun = $maxMissed
    }
} finally {
    $reader.Dispose()
    $decoder.Dispose()
}
