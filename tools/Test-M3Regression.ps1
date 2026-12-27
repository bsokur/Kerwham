#requires -Version 7.0
# Apply chapter 27 to the redacted rows from Measure-M2.ps1. These small
# samples flag investigations. They cannot establish a gameplay budget.
[CmdletBinding(DefaultParameterSetName='Trace')]
param(
    [Parameter(Mandatory, ParameterSetName='Trace')] [object[]] $Trace,
    [Parameter(Mandatory, ParameterSetName='Test')] [switch] $SelfTest
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$limits = [ordered]@{
    PrivateBytes = 10000000
    CpuPercent = 0.3
    Dedicated = 20000000
    ActiveMs = 100
    SaveMs = 200
    Shared = $null
}

function Measure-Column([double[]]$Values, [bool]$Median) {
    if (!$Values.Count -or @($Values | Where-Object { ![double]::IsFinite($_) -or $_ -lt 0 }).Count) {
        throw 'Missing or invalid measurement.'
    }
    $sorted = @($Values | Sort-Object)
    $n = $sorted.Count
    if ($Median) {
        return ($sorted[[math]::Floor(($n - 1) / 2)] + $sorted[[math]::Floor($n / 2)]) / 2
    }
    return $sorted[[math]::Ceiling(0.95 * $n) - 1]
}

function Compare-Signals($Before, $After) {
    foreach ($name in $limits.Keys) {
        $delta = $After[$name] - $Before[$name]
        [pscustomobject]@{
            Signal = $name
            Baseline = $Before[$name]
            Candidate = $After[$name]
            Increase = $delta
            Threshold = $limits[$name]
            Investigate = $null -ne $limits[$name] -and $delta -ge $limits[$name]
        }
    }
}

if ($SelfTest) {
    if ((Measure-Column @(1,3,2,9) $true) -ne 2.5 -or (Measure-Column (1..20) $false) -ne 19) {
        throw 'Unexpected median or nearest-rank percentile.'
    }
    foreach ($raised in $limits.Keys) {
        $before = @{}
        $after = @{}
        foreach ($name in $limits.Keys) {
            $before[$name] = 0
            $after[$name] = if ($name -eq $raised) { 1 + $limits[$name] } else { 0 }
        }
        $alerts = @(Compare-Signals $before $after | Where-Object Investigate)
        if ($raised -eq 'Shared') {
            if ($alerts.Count) { throw 'Shared GPU bytes are observational.' }
        } elseif ($alerts.Count -ne 1 -or $alerts[0].Signal -ne $raised) {
            throw "Missed or extra alert for $raised."
        }
    }
    'Verified five independent triggers, shared GPU observation and both estimators.'
    return
}

$pairs = @($Trace | Group-Object Pair)
if ($pairs.Count -lt 2) { throw 'Use at least two matched pairs.' }
foreach ($pair in $pairs) {
    $names = @($pair.Group.Build | Sort-Object)
    if (($names -join ',') -ne 'base,candidate') { throw 'Incomplete or duplicate pair.' }
}
$summary = @{}
foreach ($build in 'base','candidate') {
    $runs = @($Trace | Where-Object Build -EQ $build)
    $values = @{}
    foreach ($name in $limits.Keys) {
        $data = switch ($name) {
            'CpuPercent' { $runs.CpuPercent }
            'ActiveMs' { $runs.ActiveMs }
            'SaveMs' { $runs.SaveMs }
            default { $runs.Samples.$name }
        }
        $values[$name] = Measure-Column $data ($name -in 'CpuPercent','ActiveMs')
    }
    $summary[$build] = $values
}
Compare-Signals $summary.base $summary.candidate
