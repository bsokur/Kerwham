#requires -Version 7.0
# Compare trusted release test binaries on the same desktop. The workload is
# one generated, silent 960x540 window, early F9, F8 with Busy F9 and late F9.
# The test registers F8 and F9 and removes its own clips. Do not press either.
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string] $Baseline,
    [Parameter(Mandatory)] [string] $Candidate,
    [ValidateRange(2, 10)] [int] $Pairs = 4
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# Timestamp just the status messages as the redirected lines arrive. Keep
# sampling and the PowerShell pipeline off the reader thread. No titles,
# output filenames or raw lines are retained. Read only after WaitForExit.
if (!('KerwhamStatusTiming' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Diagnostics;
public sealed class KerwhamStatusTiming {
    public readonly Stopwatch Clock = new Stopwatch();
    public readonly double[] Saves = new double[3];
    public double Active;
    public int Count;
    public bool Invalid;
    private double begin;
    public void Attach(Process test) {
        test.OutputDataReceived += (_, e) => {
            var now = Clock.Elapsed.TotalMilliseconds;
            if (e.Data == null) return;
            if (e.Data.StartsWith("Kerwham replay active ", StringComparison.Ordinal))
                Active = now;
            if (e.Data.StartsWith("Saving ", StringComparison.Ordinal)) {
                if (begin > 0) Invalid = true;
                begin = now;
            }
            if (e.Data.StartsWith("Saved ", StringComparison.Ordinal)) {
                if (begin == 0 || Count >= Saves.Length) { Invalid = true; return; }
                Saves[Count++] = now - begin;
                begin = 0;
            }
        };
    }
}
'@
}

function Measure-Fixture([string]$Program, [string]$Build, [int]$Pair) {
    $exe = Get-Item -LiteralPath $Program
    if ($exe.Extension -ne '.exe' -or $exe.FullName.StartsWith('\\')) { throw 'Expected a local test binary.' }
    $run = [System.Diagnostics.Process]::new()
    $run.StartInfo.FileName = $exe.FullName
    $run.StartInfo.UseShellExecute = $false
    $run.StartInfo.RedirectStandardOutput = $true
    [void]$run.StartInfo.Environment.Remove('KERWHAM_KEEP_SYNTHETIC')
    foreach ($arg in '--exact','live::tests::static_replay_and_source_loss','--ignored','--nocapture','--test-threads=1') {
        $run.StartInfo.ArgumentList.Add($arg)
    }
    $timing = [KerwhamStatusTiming]::new()
    $timing.Attach($run)
    $samples = [Collections.Generic.List[object]]::new()
    try {
        $category = [Diagnostics.PerformanceCounterCategory]::new('GPU Process Memory')
        $timing.Clock.Start()
        if (!$run.Start()) { throw 'No test process.' }
        $run.BeginOutputReadLine()
        $prefix = "pid_$($run.Id)_"
        while (!$run.WaitForExit(1000)) {
            if ($timing.Clock.Elapsed.TotalSeconds -gt 60) { throw 'Test timed out. Inspect the test console.' }
            $run.Refresh()
            $privateBytes = $run.PrivateMemorySize64
            $gpu = $category.ReadCategory()
            $local = $gpu['Dedicated Usage']
            $shared = $gpu['Shared Usage']
            $instances = @($local.Keys | Where-Object { $_.StartsWith($prefix) })
            if (!$instances.Count -or $run.HasExited) { continue }
            [long]$dedicated = 0
            [long]$system = 0
            foreach ($instance in $instances) {
                $dedicated += $local[$instance].RawValue
                $system += $shared[$instance].RawValue
            }
            $samples.Add([pscustomobject]@{PrivateBytes=$privateBytes; Dedicated=$dedicated; Shared=$system})
        }
        $run.WaitForExit()
        $timing.Clock.Stop()
        if ($run.ExitCode -or $timing.Invalid -or $timing.Count -ne 3 -or !$timing.Active -or $samples.Count -lt 4) {
            throw "Insufficient measurements in $Build, pair $Pair."
        }
        [pscustomobject]@{
            Pair = $Pair
            Build = $Build
            Samples = $samples.ToArray()
            CpuPercent = 100 * $run.TotalProcessorTime.TotalSeconds / $timing.Clock.Elapsed.TotalSeconds / [Environment]::ProcessorCount
            ActiveMs = $timing.Active
            SaveMs = $timing.Saves
        }
    } finally {
        $run.Dispose()
    }
}

# Alternate the order so warming caches cannot systematically favor one build.
for ($pair=1; $pair -le $Pairs; ++$pair) {
    if ($pair % 2) {
        Measure-Fixture $Baseline 'base' $pair
        Measure-Fixture $Candidate 'candidate' $pair
    } else {
        Measure-Fixture $Candidate 'candidate' $pair
        Measure-Fixture $Baseline 'base' $pair
    }
}
