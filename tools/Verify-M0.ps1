#requires -Version 7.0
# Inspect a completed local M0 file independently of the recorder.
[CmdletBinding()]
param(
    [Parameter(Mandatory, Position = 0)] [string] $Path,
    [ValidateRange(1, 65536)] [int] $ExpectedPackets
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (!$env:KERWHAM_FFMPEG) { throw 'Set KERWHAM_FFMPEG to the reviewed FFmpeg SDK.' }
$bin = Join-Path $env:KERWHAM_FFMPEG 'bin'
$file = (Get-Item -LiteralPath $Path -Force).FullName
if ($file.StartsWith('\\')) { throw 'Choose a local MP4.' }

function Invoke-Inspection([string] $Name, [string[]] $Arguments) {
    $result = & (Join-Path $bin "$Name.exe") @Arguments 2>&1
    if ($LASTEXITCODE -ne 0 -or @($result).Where({ $_ -is [System.Management.Automation.ErrorRecord] }).Count) {
        throw "$Name reported an error. No successful verification."
    }
    $result
}

# Keep a read share for all passes so another writer cannot change this file.
$reader = [IO.BinaryReader]::new([IO.File]::OpenRead($file))
try {
    $source = @('-protocol_whitelist','file','-f','mov','-i',$file)
    $fields = 'stream=codec_name,profile,width,height,has_b_frames,pix_fmt,color_range,color_space,color_transfer,color_primaries,time_base,duration_ts,avg_frame_rate,bit_rate,nb_frames,nal_length_size,extradata_size:stream_disposition=default:packet=pts,dts,duration,pos,size,flags:format=duration'
    $info = Invoke-Inspection ffprobe (@('-v','error','-show_entries',$fields,'-of','json') + $source) |
        ConvertFrom-Json
    if ($info.streams.Count -ne 1) { throw 'Expected one video-only track.' }
    $v = $info.streams[0]
    if ($v.codec_name -ne 'h264' -or $v.width -ne 1920 -or $v.height -ne 1080 -or
        $v.nal_length_size -ne '4' -or $v.extradata_size -lt 7 -or $v.has_b_frames -ne 0 -or
        $v.pix_fmt -ne 'yuv420p' -or $v.color_range -ne 'tv' -or $v.color_space -ne 'bt709' -or
        $v.color_transfer -ne 'bt709' -or $v.color_primaries -ne 'bt709' -or $v.disposition.default -ne 1) {
        throw 'Unexpected AVC format, color, frame reordering or disposition.'
    }
    $count = $info.packets.Count
    if ($count -lt 1 -or $count -gt 65536 -or $count -ne [int]$v.nb_frames -or
        ($PSBoundParameters.ContainsKey('ExpectedPackets') -and $count -ne $ExpectedPackets)) {
        throw 'Packet count mismatch.'
    }
    $num, $den = $v.time_base.Split('/')
    $tick = [decimal]$num / [decimal]$den
    $seconds = [long]$v.duration_ts * $tick
    if ([Math]::Abs($seconds - 30) -gt 0.250 -or [Math]::Abs([decimal]$info.format.duration - 30) -gt 0.250) {
        throw 'Duration outside 30 s ± 250 ms.'
    }

    $end = 0L
    $lastIdr = 0L
    $maxGap = 0L
    $idrs = 0
    foreach ($p in $info.packets) {
        if ($p.pts -ne $end -or $p.dts -ne $p.pts -or $p.duration -le 0 -or $p.flags.Contains('C')) {
            throw 'Invalid timestamp, duration or corrupt packet.'
        }
        $size = [long]$p.size
        $position = [long]$p.pos
        if ($size -lt 5 -or $size -gt 8MB -or $position -lt 0 -or $position -gt $reader.BaseStream.Length - $size) {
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
        if (!$slice -or (($slice -eq 5) -ne $p.flags.Contains('K')) -or (!$end -and $slice -ne 5)) {
            throw 'Bad independent start or key flag mismatch.'
        }
        if ($slice -eq 5) {
            $maxGap = [Math]::Max($maxGap, [long]$p.pts - $lastIdr)
            $lastIdr = [long]$p.pts
            $idrs++
        }
        $end += [long]$p.duration
    }
    $tail = ($end - $lastIdr) * $tick
    if ($end -ne [long]$v.duration_ts -or $maxGap * $tick -gt 2 -or $tail -gt 2) {
        throw 'IDR gap or tail over two seconds, or inconsistent stream duration.'
    }

    $strict = @('-nostdin','-v','error','-xerror','-err_detect','explode')
    $progress = Invoke-Inspection ffmpeg ($strict + $source + @('-map','0:v:0','-fps_mode','passthrough',
        '-progress','pipe:1','-nostats','-f','null','-'))
    $decoded = [int](($progress -match '^frame=')[-1].Split('=')[1])
    if ($decoded -ne $count -or 'progress=end' -notin $progress) { throw 'Incomplete decode.' }
    $checksums = foreach ($second in 15, 29) {
        $crc = Invoke-Inspection ffmpeg ($strict + @('-ss',"$second") + $source +
            @('-map','0:v:0','-frames:v','1','-f','framecrc','-'))
        if ($crc[-1] -notmatch '^0,.*(0x[0-9a-f]{8})$') { throw "No frame after seek to $second s." }
        $Matches[1]
    }

    [pscustomobject]@{
        Video = "H.264 $($v.profile) 1920x1080 YUV420p BT.709 limited"
        AverageRate = $v.avg_frame_rate
        BitsPerSecond = [long]$v.bit_rate
        Packets = $count
        DecodedFrames = $decoded
        DecodeErrors = 0
        DurationSeconds = $seconds
        PtsEqualsDts = $true
        FirstSliceType = 5
        IdrCount = $idrs
        MaxIdrGapSeconds = $maxGap * $tick
        FinalIdrTailSeconds = $tail
        FrameCrc15s = $checksums[0]
        FrameCrc29s = $checksums[1]
    }
} finally {
    $reader.Dispose()
}
