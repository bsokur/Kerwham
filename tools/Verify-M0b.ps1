#requires -Version 7.0
# Offline reference check for the thirteen controlled M0b fixtures only.
[CmdletBinding()]
param([Parameter(Mandatory, Position=0)] [string] $Directory)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$folder = Get-Item -LiteralPath $Directory
if (!$folder.PSIsContainer -or $folder.PSProvider.Name -ne 'FileSystem' -or
    $folder.FullName.StartsWith('\\') -or [IO.DriveInfo]::new($folder.Root.FullName).DriveType -ne 'Fixed') {
    throw 'Use a local fixture directory on a fixed drive.'
}
$root = $folder.FullName
$bin = Join-Path $env:KERWHAM_FFMPEG 'bin'
$probe = Join-Path $bin 'ffprobe.exe'
$decoder = Join-Path $bin 'ffmpeg.exe'
foreach ($exe in $probe, $decoder) {
    $version = & $exe -version
    if ($LASTEXITCODE -or $version[0] -notlike '* version 9.1-full_build-www.gyan.dev *') {
        throw 'Use the same FFmpeg 9.1 shared SDK as the writer.'
    }
}
$names = 'Game','Microphone','Discord'
$hz = 600,1200,2400
# Discord starts at sample 640 with five confirmed silent AAC units. Its
# intentional marker delay stays at 5,760 samples (120 ms).
$offset = 432,0,640
$flashes = 48000,288000,528000,768000,1008000,1248000
# Retain one digest per unit of each first observed MP4 stream. Later masks
# and overlapping M4A ranges must contain byte-identical compressed payloads.
$references = @{}

# Scan the two PCM channels separately. Use managed loops here because the
# matrix contains tens of millions of samples. No external packages or files.
Add-Type -TypeDefinition @'
using System;
public static class M0bPulses {
    // Verify that the default reader kept the exact prefix of the untrimmed
    // signal. Inspect the discarded samples in both channels as well.
    public static double CheckTail(byte[] standard, byte[] untrimmed) {
        for (int i = 0; i < standard.Length; ++i)
            if (standard[i] != untrimmed[i]) throw new Exception("PCM prefix changed");
        double peak = 0;
        for (int i = standard.Length; i < untrimmed.Length; i += 2)
            peak = Math.Max(peak, Math.Abs(BitConverter.ToInt16(untrimmed, i) / 32768.0));
        if (peak > 0.005) throw new Exception("Reader discarded non-silent samples");
        return peak;
    }
    // Result contains largest foreign/own amplitude, largest quiet amplitude,
    // then measured onsets in samples. All signals are synthetic 48 kHz.
    public static double[] Scan(byte[] bytes, int own, int[] marks) {
        if (bytes.Length % 4 != 0) throw new Exception("Partial stereo frame");
        var data = new short[bytes.Length / 2];
        Buffer.BlockCopy(bytes, 0, data, 0, bytes.Length);
        var result = new double[marks.Length + 2];
        for (int channel = 0; channel < 2; ++channel) {
            int pos = 0;
            for (int j = 0; j <= marks.Length; ++j) {
                // Allow 75 ms on each side for timing and AAC transitions.
                int quietEnd = j == marks.Length ? data.Length / 2 : marks[j] - 3600;
                while (pos < quietEnd) {
                    result[1] = Math.Max(result[1], Math.Abs(data[2 * pos + channel] / 32768.0));
                    ++pos;
                }
                if (j == marks.Length) break;
                int first = -1, last = -1, stop = marks[j] + 4800 + 3600;
                if (stop > data.Length / 2) throw new Exception("Incomplete pulse window");
                for (; pos < stop; pos++) {
                    if (Math.Abs((int)data[2 * pos + channel]) < 2600) continue;
                    if (first < 0) first = pos;
                    last = pos;
                }
                if (first < 0 || Math.Abs(first - marks[j]) > 2400 || Math.Abs(last - first - 4800) > 480)
                    throw new Exception("Missing, mistimed or wrong length pulse");
                if (channel == 0) result[j + 2] = first;
                else if (Math.Abs(result[j + 2] - first) > 48) throw new Exception("Stereo timing mismatch");
                // 80 ms gives an integral cycle count at all three frequencies.
                double main = 0, foreign = 0;
                for (int f = 600; f <= 2400; f *= 2) {
                    double a = 0, b = 0;
                    for (int k = 0; k < 3840; ++k) {
                        double x = data[2 * (first + 480 + k) + channel] / 32768.0;
                        double phase = k * 2 * Math.PI * f / 48000;
                        a += x * Math.Cos(phase);
                        b += x * Math.Sin(phase);
                    }
                    double amplitude = Math.Sqrt(a*a + b*b) / 1920;
                    if (f == own) main = amplitude;
                    else foreign = Math.Max(foreign, amplitude);
                }
                if (main < 0.1 || foreign > 0.01 * main) throw new Exception("Wrong or mixed tone");
                result[0] = Math.Max(result[0], foreign / main);
            }
        }
        if (result[1] > 0.005) throw new Exception("Unexpected signal in quiet interval");
        return result;
    }
}
'@

# Decode one track to a bounded pipe. Preserve both audio channels. For video
# reduce the center of the 128x128 flash tile to one byte per decoded frame.
function Read-Track([int]$Index, [bool]$Video, [int]$Seek = -1, [switch]$ManualSkip) {
    $start = [Diagnostics.ProcessStartInfo]::new($decoder)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $options = @('-nostdin','-v','error','-xerror','-err_detect','explode')
    if ($ManualSkip) { $options += '-flags2:a','+skip_manual' }
    if ($Seek -ge 0) {
        $options += '-ss', ($Seek / 48000).ToString('F6', [cultureinfo]::InvariantCulture)
    }
    $options += $source + @('-map',"0:$Index")
    if ($Seek -ge 0) { $options += '-t','0.4' }
    if ($Video) {
        $options += '-vf','crop=96:96:16:16,scale=1:1:flags=area,format=gray','-fps_mode','passthrough','-f','rawvideo'
    } else {
        $options += '-f','s16le'
    }
    foreach ($arg in $options + 'pipe:1') { $start.ArgumentList.Add($arg) }
    $process = [Diagnostics.Process]::Start($start)
    $errors = $process.StandardError.ReadToEndAsync()
    $reader = [IO.BinaryReader]::new($process.StandardOutput.BaseStream)
    try {
        $limit = if ($Video) { 1800 } elseif ($Seek -ge 0) { 96000 } else { 5760000 }
        $data = $reader.ReadBytes($limit + 1)
        if ($data.Length -gt $limit) { throw "Excess output from $label, stream $Index." }
        $process.WaitForExit()
        if ($process.ExitCode -or $errors.Result) { throw "Decode failed for $label, stream $Index." }
        return ,$data
    } finally {
        $reader.Dispose()
        $process.Dispose()
    }
}

function Test-Variant([string]$Variant) {
    $mp4 = $Variant.Length -eq 1
    $label = if ($mp4) { "$Variant.mp4" } else { "$Variant.m4a" }
    $file = Join-Path $root "Kerwham-M0b-$label"
    $source = @('-protocol_whitelist','file','-f','mov','-i',$file)
    $fields = 'stream=index,id,codec_name,profile,width,height,has_b_frames,pix_fmt,color_range,color_space,color_transfer,color_primaries,time_base,start_pts,duration_ts,nb_frames,sample_rate,channels,channel_layout,extradata_size:stream_tags=handler_name:stream_disposition=default:packet=stream_index,pts,dts,duration,flags'
    $fields += ',data_hash:packet_side_data=side_data_type,skip_samples,discard_padding,skip_reason,discard_reason'
    $info = & $probe -v error -read_intervals '%+#8193' -show_data_hash sha256 -show_entries $fields -of json @source |
        ConvertFrom-Json
    if ($LASTEXITCODE -or $info.packets.Count -gt 8192) { throw "Invalid input $label." }
    # -1 denotes video. Audio indices are in source order, not mask order.
    $tracks = if ($mp4) {
        -1
        foreach ($n in 0..2) { if ([int]$Variant -band (1 -shl $n)) { $n } }
    } elseif ($Variant -eq 'Short') { 2 } elseif ($Variant -eq 'Early') { 0 }
    else { [array]::IndexOf($names,$Variant) }
    $tracks = @($tracks)
    if ($info.streams.Count -ne $tracks.Count) { throw "Wrong stream count in $label." }
    # The six verified flashes anchor the comparison. Also reject any two
    # sources more than 50 ms apart after removing the deliberate offset.
    $earliest = [double[]]::new($flashes.Count)
    $latest = [double[]]::new($flashes.Count)
    for ($i = 0; $i -lt $tracks.Count; $i++) {
        $s = $info.streams[$i]
        $n = $tracks[$i]
        $video = $n -eq -1
        $track = if ($video) { 'VideoHandler' } else { $names[$n] }
        $default = [int]($video -or $i -eq [int]$mp4)
        $start = 0
        $end = 1440000
        $markers = $flashes
        if ($s.index -ne $i -or [int]$s.id -ne $i + 1 -or $s.tags.handler_name -cne $track -or
            $s.disposition.default -ne $default -or $s.extradata_size -lt 2) {
            throw "Incorrect ID, name, flags or configuration in $label, stream $i."
        }
        if ($video) {
            if ($s.codec_name -ne 'h264' -or $s.profile -ne 'High' -or $s.width -ne 1920 -or
                $s.height -ne 1080 -or $s.has_b_frames -or $s.pix_fmt -ne 'yuv420p' -or
                $s.color_range -ne 'tv' -or $s.color_space -ne 'bt709' -or
                $s.color_transfer -ne 'bt709' -or $s.color_primaries -ne 'bt709') {
                throw "Unexpected video format in $label."
            }
            $count = 1800
            $step = 800
        } else {
            if ($s.codec_name -ne 'aac' -or $s.profile -ne 'LC' -or $s.channels -ne 2 -or
                $s.channel_layout -ne 'stereo' -or $s.sample_rate -ne '48000' -or $s.time_base -ne '1/48000') {
                throw "Unexpected AAC format in $label, $track."
            }
            $step = 1024
            $first = $offset[$n]
            $delay = if ($n -eq 2) { 5760 } else { 0 }
            if ($mp4) {
                $start = $first
            } elseif ($Variant -eq 'Early') {
                $first = -47696
                $end = 0
            } elseif ($Variant -eq 'Short') {
                $end = $first + 384000
            } else {
                $first += [int][Math]::Ceiling((720000 - $first) / $step) * $step
            }
            $count = [int][Math]::Floor(($end - $first) / $step)
            $markers = if ($Variant -eq 'Early') { 12000 } else {
                foreach ($flash in $flashes) {
                    $at = $flash + $delay - $first
                    if ($at -ge 0 -and $at -lt $count * $step) { $at }
                }
            }
            $markers = @($markers)
        }

        # Check the actual presentation and decode clocks against the model.
        $packets = $info.packets.Where({ $_.stream_index -eq $i })
        $num, $den = $s.time_base.Split('/')
        $scale = 48000.0 * [int]$num / [int]$den
        if ($packets.Count -ne $count -or [int]$s.nb_frames -ne $count -or
            [Math]::Round($s.start_pts * $scale) -ne $start -or
            [Math]::Round($s.duration_ts * $scale) -ne $count * $step) { throw "Incorrect duration or count for $label, $track." }
        $pos = $start
        $discard = 0
        $standardSamples = $manualSamples = $null
        $hashes = @($packets.data_hash)
        if ($hashes.Count -ne $count -or ($hashes -notmatch '^SHA256:[a-f0-9]{64}$')) {
            throw "Missing packet digest for $label, $track."
        }
        if ($mp4 -and !$references.ContainsKey($track)) {
            $references[$track] = $hashes
        } elseif ($Variant -ne 'Early') {
            # The Early clip is entirely before the common video origin.
            $skip = if ($mp4) { 0 } else { [int](($first - $offset[$n]) / $step) }
            for ($unit = 0; $unit -lt $count; $unit++) {
                if ($hashes[$unit] -cne $references[$track][$skip + $unit]) {
                    throw "Changed payload for $label, $track, unit $unit."
                }
            }
        }
        foreach ($p in $packets) {
            if ($p.pts -ne $p.dts -or [Math]::Round($p.pts * $scale) -ne $pos -or
                [Math]::Round($p.duration * $scale) -ne $step -or $p.flags.Contains('C')) {
                throw "Gap, reordering or bad duration in $label, $track at sample $pos."
            }
            # FFmpeg 9.1 MOV may report the initial edit offset again as
            # padding on the final AAC unit. Only accept that exact signature.
            if ($p.PSObject.Properties['side_data_list']) {
                foreach ($side in $p.side_data_list) {
                    if ($side.side_data_type -ne 'Skip Samples') { continue }
                    if ($side.skip_samples -eq 0 -and $side.discard_padding -eq 0) { continue }
                    if (!$mp4 -or $video -or $start -le 0 -or $start -ge 1024 -or $discard -or
                        $pos -ne $start + ($count-1) * $step -or $side.skip_samples -ne 0 -or
                        $side.discard_padding -ne $start -or $side.skip_reason -or $side.discard_reason) {
                        throw "Unexpected sample skip or padding in $label, $track at sample $pos."
                    }
                    $discard = $side.discard_padding
                }
            }
            $pos += $step
        }

        $full = Read-Track $i $video
        $foreign = $quiet = 0.0
        if ($video) {
            if ($full.Length -ne $count) { throw "Truncated video in $label." }
            for ($frame = 0; $frame -lt $count; $frame++) {
                $white = $frame % 300 -in (60..65)
                if (($full[$frame] -ge 200) -ne $white) { throw "Wrong flash at frame $frame in $label." }
            }
            $errors = @(0) * $markers.Count
        } else {
            if ($full.Length -ne ($count * $step - $discard) * 4) { throw "Incorrect PCM length in $label, $track." }
            $standardSamples = $full.Length / 4
            $metrics = [M0bPulses]::Scan($full, $hz[$n], $markers)
            $foreign = $metrics[0]
            $quiet = $metrics[1]
            if ($discard) {
                $raw = Read-Track $i $false -ManualSkip
                if ($raw.Length -ne $count * $step * 4) { throw "Incomplete untrimmed decode in $label, $track." }
                $manualSamples = $raw.Length / 4
                $quiet = [Math]::Max($quiet, [M0bPulses]::CheckTail($full, $raw))
            }
            $errors = foreach ($j in 0..($markers.Count-1)) {
                $lag = $metrics[$j+2] - $markers[$j]
                if ($mp4) {
                    $earliest[$j] = [Math]::Min($earliest[$j], $lag)
                    $latest[$j] = [Math]::Max($latest[$j], $lag)
                    if ($latest[$j] - $earliest[$j] -gt 2400) { throw "Marker $j out of sync in $label." }
                }
                $lag
            }
        }
        # Accurate input seeks anchor 150 ms before each target. Check the
        # new decoder's pulse position and tone, not just its exit status.
        $seekErrors = foreach ($j in @(0,[int][Math]::Floor($markers.Count/2),($markers.Count-1)) | Select-Object -Unique) {
            $chunk = Read-Track $i $video ($start + $markers[$j] - 7200)
            if ($video) {
                $frame = 0
                while ($frame -lt $chunk.Length -and $chunk[$frame] -lt 200) { $frame++ }
                if ($frame -eq $chunk.Length -or [Math]::Abs($frame - 9) -gt 1) { throw "Bad video seek in $label." }
                ($frame - 9) * 800
            } else {
                $metrics = [M0bPulses]::Scan($chunk, $hz[$n], @(7200))
                $foreign = [Math]::Max($foreign,$metrics[0])
                $quiet = [Math]::Max($quiet,$metrics[1])
                $metrics[2] - 7200
            }
        }
        $errors = @($errors)
        [pscustomobject]@{
            File = $label
            Id = [int]$s.id
            Handler = $track
            Default = $default
            Packets = $count
            Start48k = $start
            Samples48k = $count * $step
            ReaderDiscardSamples = $discard
            DefaultPcmSamples = $standardSamples
            ManualPcmSamples = $manualSamples
            MarkerSamples = @(foreach ($j in 0..($markers.Count-1)) { $markers[$j] + $start + $errors[$j] })
            MarkerErrorSamples = $errors
            SeekErrorSamples = @($seekErrors)
            PeakForeignRatio = $foreign
            PeakQuietAmplitude = $quiet
        }
    }
}

foreach ($case in (0..7) + $names + 'Short' + 'Early') { Test-Variant "$case" }
