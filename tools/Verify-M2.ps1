#requires -Version 7.0
# Read-only check of the retained synthetic live replay fixtures.
[CmdletBinding()]
param(
    [Parameter(Mandatory, Position = 0)] [string] $Directory,
    [switch] $Still,
    [switch] $Randomized
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$bin = Join-Path $env:KERWHAM_FFMPEG 'bin'
$folder = (Get-Item -LiteralPath $Directory).FullName
if ($folder.StartsWith('\\')) { throw 'Choose a local synthetic test directory.' }
$files = @(Get-ChildItem -LiteralPath $folder -File | Sort-Object Name)
if ($Randomized) {
    if ($files.Count -ne 100) { throw 'Expected exactly 100 clips.' }
    $Still = [switch]::Present
    # Sort by request number. A wall clock change cannot reorder the jobs.
    $files = @($files | Sort-Object { [int]$_.BaseName.Split('-')[2] })
    $seed = 0x27b18f1bL
} elseif ($files.Count -ne 3) { throw 'Expected exactly three clips.' }

function Invoke-Inspection([string] $Command, [string[]] $Arguments) {
    $result = & (Join-Path $bin "$Command.exe") @Arguments 2>&1
    if ($LASTEXITCODE -ne 0) { throw "$Command failed the synthetic check." }
    $result
}

function Read-Metric($Lines, [string] $Label) {
    $metrics = @($Lines | ForEach-Object {
        if ("$_" -match ($Label + ': ([-.0-9]+|-inf)$')) {
            if ($Matches[1] -eq '-inf') { [double]::NegativeInfinity }
            else { [double]::Parse($Matches[1], [cultureinfo]::InvariantCulture) }
        }
    })
    if (!$metrics.Count) { throw "Missing $Label." }
    $metrics
}

function Test-AccessUnits($File, $Packets) {
    $reader = [System.IO.BinaryReader]::new([System.IO.File]::OpenRead($File))
    $count = 0
    try {
        foreach ($p in $Packets) {
            $size = [long]$p.size
            $position = [long]$p.pos
            if ($size -lt 5 -or $size -gt 4MB -or $position -lt 0 -or $position -gt $reader.BaseStream.Length - $size) {
                throw 'Packet lies outside the supported bounds.'
            }
            $reader.BaseStream.Position = $position
            $limit = $position + $size
            $slice = 0
            while ($reader.BaseStream.Position -lt $limit) {
                if ($limit - $reader.BaseStream.Position -lt 5) { throw 'Truncated NAL.' }
                $length = [System.Buffers.Binary.BinaryPrimitives]::ReverseEndianness($reader.ReadInt32())
                if ($length -le 0 -or $length -gt $limit - $reader.BaseStream.Position) { throw 'Invalid NAL size.' }
                $header = $reader.ReadByte()
                $type = $header -band 31
                if (($header -band 128) -or $type -notin (1,5,6,7,8,9,10,11,12)) { throw 'Invalid NAL type.' }
                if ($type -in (1,5)) {
                    if ($slice -and $slice -ne $type) { throw 'Mixed IDR and ordinary slices.' }
                    $slice = $type
                }
                $reader.BaseStream.Position += $length - 1
            }
            if (!$slice -or (($slice -eq 5) -ne $p.flags.Contains('K')) -or (!$count -and $slice -ne 5)) {
                throw 'Bad independent start or key flag mismatch.'
            }
            ++$count
        }
    } finally {
        $reader.Dispose()
    }
}

for ($i = 0; $i -lt $files.Count; ++$i) {
    $file = $files[$i]
    $video = $i -eq 1
    if ($Randomized) {
        # Replay the seeded test commands independently of file extensions.
        if ([int]$file.BaseName.Split('-')[2] -ne $i + 1) { throw 'Missing or duplicate request.' }
        $seed = (1664525L * $seed + 1013904223L) -band 4294967295L
        $video = $seed -lt 2147483648L
    }
    $ext = if ($video) { '.mp4' } else { '.m4a' }
    if ($file.Extension -ne $ext) { throw 'Unexpected save order.' }
    $metadata = Invoke-Inspection ffprobe @('-v','error','-show_streams','-show_packets','-of','json',$file.FullName) | ConvertFrom-Json
    $streams = @($metadata.streams)
    $sound = $streams[-1]
    if ($streams.Count -ne 1 + [int]$video -or $sound.codec_name -ne 'aac' -or
        $sound.tags.handler_name -cne 'Game' -or $sound.disposition.default -ne 1 -or
        $sound.sample_rate -ne '48000' -or $sound.channels -ne 2) { throw 'Unexpected audio mapping.' }
    $seconds = [double]$streams[0].duration
    if ($seconds -le 0 -or (!$video -and $seconds -gt 15) -or [double]$streams[0].start_time -ne 0) {
        throw 'Invalid selection duration or origin.'
    }
    # The generated FFplay source stays at 960x540 under the 1080p cap.
    if ($video -and ($streams[0].codec_name -ne 'h264' -or $streams[0].width -ne 960 -or
        $streams[0].height -ne 540 -or $streams[0].nal_length_size -ne 4 -or $streams[0].has_b_frames -ne 0 -or
        [double]$sound.start_time -lt 0 -or [double]$sound.start_time -gt 0.022 -or
        [Math]::Abs([double]$sound.start_time + [double]$sound.duration - $seconds) -gt 0.022)) {
        throw 'Unexpected video format or audio edge.'
    }
    $last = @{}
    $key = -1
    foreach ($packet in $metadata.packets) {
        $id = $packet.stream_index
        if ($packet.pts -ne $packet.dts -or $packet.duration -le 0 -or
            ($last.ContainsKey($id) -and $packet.pts -ne $last[$id])) { throw 'Discontinuous packet clock.' }
        $last[$id] = $packet.pts + $packet.duration
        if ($packet.codec_type -eq 'audio') {
            if ($packet.duration -ne 1024) { throw 'Partial AAC packet.' }
        } else {
            $time = [double]$packet.pts_time
            if ($key -ge 0 -and $time - $key -gt 2.000001) { throw 'Long GOP.' }
            if ($packet.flags.Contains('K')) { $key = $time }
            if ($key -lt 0) { throw 'Dependent start.' }
        }
    }
    if ($video -and ($key -lt 0 -or $seconds - $key -gt 2.000001)) { throw 'Missing key or incomplete tail.' }
    $decode = @('-v','error','-xerror','-err_detect','explode')
    Invoke-Inspection ffmpeg ($decode + @('-i',$file.FullName,'-map','0','-f','null','-')) | Out-Null
    if ($video) {
        $pictures = @($metadata.packets | Where-Object codec_type -eq video)
        Test-AccessUnits $file.FullName $pictures
        foreach ($picture in @($pictures[[math]::Floor($pictures.Count/2)], $pictures[-1])) {
            # Start just before that PTS for a static clip with sparse frames.
            $time = [math]::Max(0.0, [double]$picture.pts_time - 0.001)
            $seek = $time.ToString('F6',[cultureinfo]::InvariantCulture)
            Invoke-Inspection ffmpeg ($decode + @('-ss',$seek,'-i',$file.FullName,'-map','0:v','-frames:v','1','-abort_on','empty_output','-f','null','-')) | Out-Null
        }
    }
    foreach ($target in @($seconds/2; $seconds - 0.05)) {
        $seek = $target.ToString('F6',[cultureinfo]::InvariantCulture)
        Invoke-Inspection ffmpeg ($decode + @('-ss',$seek,'-i',$file.FullName,'-map','0:a','-frames:a','1','-abort_on','empty_output','-f','null','-')) | Out-Null
    }
    $stats = Invoke-Inspection ffmpeg @('-hide_banner','-nostats','-i',$file.FullName,'-vn','-af','astats','-f','null','-')
    $rms = @(Read-Metric $stats 'RMS level dB')
    if (!$Still) {
        # Measure energy in a 10 Hz band. Near-silent AAC priming can bias
        # zero-crossing counts substantially in a warm-up clip.
        $filtered = Invoke-Inspection ffmpeg @('-hide_banner','-nostats','-i',$file.FullName,'-vn','-af','bandpass=f=997:t=h:w=10,astats','-f','null','-')
        $tone = @(Read-Metric $filtered 'RMS level dB')
    }
    for ($c=0; $c -lt 2; ++$c) {
        if ($Still) {
            if ($rms[$c] -gt -75) { throw 'Unexpected signal in quiet process.' }
        } elseif ($rms[$c] -lt -70 -or $rms[$c] - $tone[$c] -gt 3) {
            throw 'Missing game marker.'
        }
    }
    [pscustomobject]@{Type=$ext; Seconds=$seconds; Packets=$metadata.packets.Count; RmsDb=$rms[-1]; Still=$Still.IsPresent}
}
