#requires -Version 7.0
# Offline only. One row per measurement window, all tick fields in 100 ns.
# Pair within a round before taking medians. Pool intervals separately to
# expose effects of drift or an outlier hidden by a short trial's median.
[CmdletBinding()]
param([Parameter(Mandatory)][string] $Path)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Get-Median([double[]] $Values) {
    $sorted = @($Values | Sort-Object)
    $mid = $sorted.Count -shr 1
    if ($sorted.Count % 2) { return $sorted[$mid] }
    return ($sorted[$mid - 1] + $sorted[$mid]) / 2
}

$rows = @(foreach ($row in Import-Csv -LiteralPath $Path) {
    if (!$row.Study.Trim() -or !$row.Round.Trim() -or !$row.Mode.Trim()) {
        throw 'Each window needs a study, round and mode.'
    }
    $off = $row.Mode -eq 'Off'
    $fields = @('Intervals', 'SpanTicks', 'P99Ticks', 'WallTicks')
    if (!$off) { $fields += 'Inputs', 'Repeats', 'Skips' }
    foreach ($field in $fields) {
        if ($row.$field -notmatch '^[0-9]+$') { throw "Invalid $field in $($row.Mode)" }
        $row.$field = [long]$row.$field
    }
    if (!$row.Intervals -or !$row.P99Ticks -or $row.P99Ticks -gt $row.SpanTicks -or
        $row.SpanTicks -gt $row.WallTicks -or (!$off -and $row.Repeats -gt $row.Inputs)) {
        throw "Inconsistent counters in $($row.Mode)"
    }
    [pscustomobject]@{
        Study = $row.Study
        Round = $row.Round
        Mode = $row.Mode
        Intervals = $row.Intervals
        Span = $row.SpanTicks
        Fps = 1e7 * $row.Intervals / $row.SpanTicks
        P99 = $row.P99Ticks
        Fresh = if (!$off) { 1e7 * ($row.Inputs - $row.Repeats) / $row.WallTicks }
        Skips = $row.Skips
        Repeats = $row.Repeats
    }
})
if (!$rows.Count) { throw 'No measurement windows.' }

foreach ($study in $rows | Group-Object Study) {
    $rounds = @($study.Group | Group-Object Round)
    $modes = @($study.Group.Mode | Sort-Object -Unique)
    if ($modes -notcontains 'Off' -or $modes -notcontains 'Current') {
        throw "Missing control in $($study.Name)"
    }
    $pairs = foreach ($round in $rounds) {
        $byMode = @{}
        foreach ($window in $round.Group) {
            if ($byMode.ContainsKey($window.Mode)) { throw "Duplicate $($window.Mode) window" }
            $byMode[$window.Mode] = $window
        }
        if ($byMode.Count -ne $modes.Count) { throw "Incomplete round $($round.Name)" }
        foreach ($window in $round.Group) {
            if ($window.Mode -eq 'Off') { continue }
            [pscustomobject]@{
                Mode = $window.Mode
                Loss = 100 * (1 - $window.Fps / $byMode.Off.Fps)
                Rise = 100 * ($window.P99 / $byMode.Off.P99 - 1)
                Change = 100 * ($window.Fps / $byMode.Current.Fps - 1)
            }
        }
    }
    foreach ($group in $study.Group | Group-Object Mode) {
        $runs = $group.Group
        $paired = @($pairs | Where-Object Mode -eq $group.Name)
        $span = ($runs | Measure-Object Span -Sum).Sum
        [pscustomobject]@{
            Study = $study.Name
            Mode = $group.Name
            Rounds = $runs.Count
            PooledFps = [math]::Round(1e7 * ($runs | Measure-Object Intervals -Sum).Sum / $span, 2)
            LossPct = if ($paired.Count) { [math]::Round((Get-Median $paired.Loss), 2) }
            P99RisePct = if ($paired.Count) { [math]::Round((Get-Median $paired.Rise), 2) }
            VsCurrentPct = if ($paired.Count) { [math]::Round((Get-Median $paired.Change), 2) }
            FreshFps = if ($paired.Count) { [math]::Round((Get-Median $runs.Fresh), 2) }
            Skips = if ($paired.Count) { ($runs | Measure-Object Skips -Sum).Sum }
            Repeats = if ($paired.Count) { ($runs | Measure-Object Repeats -Sum).Sum }
        }
    }
}
