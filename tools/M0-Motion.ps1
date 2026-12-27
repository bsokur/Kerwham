#requires -Version 7.0
# Run -Play in a separate console, select this window only, then close with Q.
[CmdletBinding()]
param(
    [Parameter(Mandatory, ParameterSetName='Player')] [switch] $Play,
    [Parameter(Mandatory, ParameterSetName='Inspect', Position=0)] [string] $Path,
    [Parameter(ParameterSetName='Inspect')] [string] $PresentLog,
    [Parameter(ParameterSetName='Inspect')] [long] $OriginTicks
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

# Native fixture timestamps are QPC ticks sampled just before Present. DXGI
# statistics may arrive later, repeat or be unavailable. Match counts only.
$correlate = $PSBoundParameters.ContainsKey('PresentLog')
if ($correlate -ne $PSBoundParameters.ContainsKey('OriginTicks')) {
    throw 'Supply both -PresentLog and -OriginTicks, or neither.'
}
if ($correlate) {
    $csv = Get-Item -LiteralPath $PresentLog
    if ($csv.Length -gt 8MB) { throw 'Unexpected fixture CSV size.' }
    $lines = @(Get-Content -LiteralPath $csv.FullName -TotalCount 16002)
    $header = 'id,qpc_hz,before_qpc,after_qpc,present_hr,count_hr,present_count,' +
        'stats_hr,stats_present_count,present_refresh_count,sync_refresh_count,sync_qpc'
    if ($lines.Count -lt 3 -or $lines.Count -gt 16001 -or
        $lines[0] -cne $header -or
        $lines[1..($lines.Count - 1)] -notmatch '^(?:-?[0-9]{1,19},){11}-?[0-9]{1,19}$') {
        throw 'Invalid fixture CSV rows.'
    }
    $rows = @($lines | ConvertFrom-Csv)
    $hz = [long]$rows[0].qpc_hz
    $observed = [Collections.Generic.Dictionary[long,long]]::new()
    $decoded = [Collections.Generic.HashSet[int]]::new()
    $last = 0L
    for ($i = 0; $i -lt $rows.Count; $i++) {
        $r = $rows[$i]
        if ($hz -le 0 -or [long]$r.qpc_hz -ne $hz -or [int]$r.id -ne $i -or
            [long]$r.before_qpc -le $last -or [long]$r.after_qpc -lt [long]$r.before_qpc) {
            throw "Invalid fixture ID or clock in row $i."
        }
        $last = [long]$r.after_qpc
        if ($r.stats_hr -eq '0' -and [long]$r.stats_present_count -gt 0) {
            [void]$observed.TryAdd([long]$r.stats_present_count, [long]$r.present_refresh_count)
        }
    }
    $minOffset = [decimal]::MaxValue
    $maxOffset = [decimal]::MinValue
}

# Read raw bytes through a binary stream on every PowerShell 7 version.
$start = [Diagnostics.ProcessStartInfo]::new((Join-Path $bin 'ffmpeg.exe'))
$start.UseShellExecute = $false
$start.RedirectStandardOutput = $true
$start.CreateNoWindow = $true
$source = @('-protocol_whitelist','file','-f','mov','-i',(Get-Item -LiteralPath $Path).FullName)
if ($correlate) {
    $probe = & (Join-Path $bin 'ffprobe.exe') -v error -read_intervals '%+#65537' -show_entries packet=pts:stream=time_base -of json @source |
        ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $probe.streams.Count -ne 1 -or $probe.streams[0].time_base -ne '1/10000000' -or
        $probe.packets.Count -gt 65536 -or $probe.packets[0].pts -ne 0) { throw 'Invalid M0 packet clock.' }
    $times = @($probe.packets | ForEach-Object { [long]$_.pts / 1e7 })
    if ($OriginTicks -lt [decimal]$rows[0].before_qpc * 10000000 / $hz -or
        $OriginTicks + [long]$probe.packets[-1].pts -gt [decimal]$last * 10000000 / $hz) {
        throw 'Capture and fixture clocks do not overlap for the entire recording.'
    }
} else {
    $times = @(& (Join-Path $bin 'ffprobe.exe') -v error -read_intervals '%+#65537' -show_entries packet=pts_time -of csv=p=0 @source)
    if ($LASTEXITCODE -ne 0 -or $times.Count -gt 65536) { throw 'Invalid timestamp stream.' }
}
$unmatched = 0
$longest = 0.0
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
        if ($frames -ge $times.Count) { throw 'No packet time for a decoded frame.' }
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
            $seconds = [double]$times[$frames] - [double]$times[$frames - 1]
            $longest = [Math]::Max($longest,$seconds)
            # Check each interval at the fixture's nominal cadence. A match
            # localizes the missing ID to a time gap, not a specific cause.
            if ($delta -ne [Math]::Round(60 * $seconds)) { $unmatched++ }
            if (!$delta) { $duplicates++ }
            if ($delta -gt 32767) { throw "Reversed frame IDs at frame $frames." }
            if ($delta -gt 1) {
                $gaps++
                $missed += $delta - 1
                $maxMissed = [Math]::Max($maxMissed, $delta - 1)
            }
        }
        if ($correlate) {
            if ($id -ge $rows.Count -or $id -lt $previous -or $rows[$id].present_hr -ne '0') {
                throw "No successful matching native presentation for decoded ID $id."
            }
            [void]$decoded.Add($id)
            $wgcTicks = [decimal]$OriginTicks + [long]$probe.packets[$frames].pts
            $offset = $wgcTicks / 10000 - [decimal]$rows[$id].before_qpc * 1000 / $hz
            $minOffset = [Math]::Min($minOffset, $offset)
            $maxOffset = [Math]::Max($maxOffset, $offset)
        }
        $previous = $id
        $frames++
    }
    $decoder.WaitForExit()
    if ($decoder.ExitCode -ne 0 -or $frames -ne $times.Count -or $frames -lt 2 -or $duplicates -eq $frames - 1) {
        throw 'No valid moving frame sequence.'
    }
    $result = [ordered]@{
        DecodedFrames = $frames
        FirstId = $first
        LastId = $previous
        SourceFrameSpan = $frames + $missed - $duplicates
        MissingIds = $missed
        UnmatchedTimeSteps = $unmatched
        LongestStepMs = [Math]::Round(1000 * $longest, 3)
        Duplicates = $duplicates
        GapCount = $gaps
        LargestMissingRun = $maxMissed
    }
    if ($correlate) {
        $valid = $matched = $matchedMissing = 0
        $counts = [Collections.Generic.HashSet[long]]::new()
        $maxGap = 0L
        $lastRefreshId = -2
        $refreshSteps = $singleSteps = 0
        $maxStep = 0L
        for ($i = $first; $i -le $previous; $i++) {
            $r = $rows[$i]
            if ($i -gt $first) {
                $maxGap = [Math]::Max($maxGap, [long]$r.before_qpc - [long]$rows[$i-1].before_qpc)
            }
            if ($r.present_hr -ne '0') { continue }
            $valid++
            if ($r.count_hr -ne '0' -or [long]$r.present_count -le 0) { continue }
            $count = [long]$r.present_count
            if (!$counts.Add($count)) { throw 'Ambiguous repeated native submission count.' }
            if ($observed.ContainsKey($count)) {
                $matched++
                if (!$decoded.Contains($i)) { $matchedMissing++ }
                # Only compare neighboring source IDs with statistics for both.
                $refresh = $observed[$count]
                if ($lastRefreshId -eq $i - 1) {
                    $step = ($refresh - $lastRefresh) -band 0xffffffffL
                    $maxStep = [Math]::Max($maxStep, $step)
                    $refreshSteps++
                    if ($step -eq 1) { $singleSteps++ }
                }
                $lastRefresh = $refresh
                $lastRefreshId = $i
            }
        }
        $result.ValidPresents = $valid
        $result.PresentIdsWithCounts = $counts.Count
        $result.IdsWithDxgiStats = $matched
        $result.MissingIdsWithDxgiStats = $matchedMissing
        $result.AdjacentRefreshSteps = $refreshSteps
        $result.SingleRefreshSteps = $singleSteps
        $result.MaxRefreshStep = $maxStep
        $result.MinSubmitToWgcMs = [Math]::Round($minOffset, 4)
        $result.MaxSubmitToWgcMs = [Math]::Round($maxOffset, 4)
        $result.MaxSubmitGapMs = [Math]::Round([decimal]$maxGap * 1000 / $hz, 4)
    }
    [pscustomobject]$result
} finally {
    $reader.Dispose()
    $decoder.Dispose()
}
