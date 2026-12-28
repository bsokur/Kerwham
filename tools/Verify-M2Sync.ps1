#requires -Version 7.0
# Independent analysis of the retained synthetic_sync_matrix fixtures only.
# Set KERWHAM_KEEP_SYNTHETIC=1 for the accelerated matrix. For a real-time
# 30-minute three-source trial set KERWHAM_M2_SYNC_REALTIME=1800, then pass
# -Realtime here. The seven other source combinations run accelerated.
[CmdletBinding()]
param(
    [Parameter(Mandatory,Position=0)][string] $Directory,
    [switch] $Realtime
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = Get-Item -LiteralPath $Directory
if (!$root.PSIsContainer -or $root.PSProvider.Name -ne 'FileSystem' -or
    $root.FullName.StartsWith('\\') -or [IO.DriveInfo]::new($root.Root.FullName).DriveType -ne 'Fixed') {
    throw 'Use a local fixture directory on a fixed drive.'
}
$bin = Join-Path $env:KERWHAM_FFMPEG 'bin'
$decoder = Join-Path $bin 'ffmpeg.exe'
$probe = Join-Path $bin 'ffprobe.exe'
$names = 'Game','Microphone','Discord'
$hz = 600,1200,2400
$hashes = @{}

# Both channels must have the expected pulse, no other marker and quiet
# samples between pulses. The 80 ms spectrum window excludes AAC edges.
if (!('ReplayMarker' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
public static class ReplayMarker {
    private static double Bin(short[] pcm, int first, int channel, int hz) {
        double x=0, y=0;
        for(int k=0;k<3840;++k){
            double a=pcm[2*(first+480+k)+channel] / 32768.0;
            double phase=2*Math.PI*hz*k/48000;
            x+=a*Math.Cos(phase);
            y+=a*Math.Sin(phase);
        }
        return Math.Sqrt(x*x+y*y)/1920;
    }
    // Return peak foreign/own amplitude and the stereo onset errors in samples.
    public static double[] Scan(byte[] raw,int[] tones,int[] positions) {
        if (raw.Length%4!=0) throw new Exception("Incomplete stereo sample");
        var pcm=new short[raw.Length/2];
        Buffer.BlockCopy(raw,0,pcm,0,raw.Length);
        var result=new double[1+2*positions.Length];
        for(int c=0;c<2;c++){
            int i=0;
            for(int j=0;j<positions.Length;j++){
                int start=positions[j]-3600, end=positions[j]+4800+3600;
                if(start<i || end>pcm.Length/2) throw new Exception("Invalid marker window");
                for(;i<start;i++) Quiet(pcm[2*i+c]);
                int first=-1, last=-1;
                for(;i<end;i++) {
                    if(Math.Abs((int)pcm[2*i+c]) < 2600) continue;
                    if(first<0) first=i;
                    last=i;
                }
                if(first<0 || Math.Abs(first-positions[j])>2400 || Math.Abs(last-first-4800)>480)
                    throw new Exception("Missing, mistimed or incomplete marker");
                result[2*j+1+c]=first-positions[j];
                if(c==1 && Math.Abs(result[2*j+1]-result[2*j+2])>48)
                    throw new Exception("Stereo onsets differ by more than 1 ms");
                double own=1;
                foreach(int hz in tones) {
                    double level=Bin(pcm,first,c,hz);
                    if(level<0.1) throw new Exception("Missing marker at "+hz+" Hz");
                    own=Math.Min(own,level);
                }
                foreach(int f in new int[]{600,1200,2400,3600}){
                    if(Array.IndexOf(tones,f)>=0) continue;
                    double leakage=Bin(pcm,first,c,f)/own;
                    if(leakage>0.01) throw new Exception("Foreign marker");
                    result[0]=Math.Max(result[0],leakage);
                }
            }
            for(;i<pcm.Length/2;i++) Quiet(pcm[2*i+c]);
        }
        return result;
    }
    private static void Quiet(short v) {
        if(Math.Abs((int)v)>164) throw new Exception("Unexpected signal between markers");
    }
    // A fourth tone deliberately mixed into a local counterexample must fail.
    public static void NegativeControl() {
        var data=new short[2*19200];
        for(int i=0;i<4800;i++){
            double x=2*Math.PI*i/48000;
            short v=(short)(12000*Math.Sin(600*x)+3000*Math.Sin(3600*x));
            data[2*(7200+i)]=data[2*(7200+i)+1]=v;
        }
        var raw=new byte[data.Length*2];
        Buffer.BlockCopy(data,0,raw,0,raw.Length);
        try { Scan(raw,new int[]{600},new int[]{7200}); }
        catch(Exception e) when(e.Message=="Foreign marker") { return; }
        throw new Exception("Negative control did not reject the excluded tone");
    }
}
'@
}
[ReplayMarker]::NegativeControl()

function Read-MarkerTrack([int]$Index,[bool]$Video,[int]$Seek = -1) {
    $start = [Diagnostics.ProcessStartInfo]::new($decoder)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $options = @('-nostdin','-v','error','-xerror','-err_detect','explode')
    if ($Seek -ge 0) {
        $options += '-ss', ($Seek / 48000).ToString('F6',[cultureinfo]::InvariantCulture)
    } elseif (!$Video) {
        # Inspect whole final packets even when FFmpeg repeats the edit offset
        # as end padding. The writer checks that exact signature separately.
        $options += '-flags2:a','+skip_manual'
    }
    $options += $inputOptions + @('-map',"0:$Index")
    if ($Seek -ge 0) { $options += '-t','0.4' }
    if ($Video) {
        $options += '-vf','crop=96:96:16:16,scale=1:1:flags=area,format=gray','-fps_mode','passthrough','-f','rawvideo'
    } else { $options += '-f','s16le' }
    foreach ($arg in $options + 'pipe:1') { $start.ArgumentList.Add($arg) }
    $process = [Diagnostics.Process]::Start($start)
    $errors = $process.StandardError.ReadToEndAsync()
    $reader = [IO.BinaryReader]::new($process.StandardOutput.BaseStream)
    try {
        $limit = if ($Video) { 900 } elseif ($Seek -ge 0) { 96000 } else { 2880000 }
        $data = $reader.ReadBytes($limit+1)
        if ($data.Length -gt $limit) { throw 'Excess decoder output.' }
        $process.WaitForExit()
        if ($process.ExitCode -or $errors.Result) { throw "Decode failed for $Case stream $Index." }
        return ,$data
    } finally {
        $reader.Dispose()
        $process.Dispose()
    }
}

function Test-MarkerCase([string]$Case) {
    $audioOnly = $Case -cin $names
    $warm = $Case -eq 'warm'
    $long = $Realtime -and ($Case -eq '7' -or $audioOnly)
    $seconds = if ($warm) { 12 } else { 15 }
    $sourceStart = if ($warm) { 0 } elseif ($long) { 1785 } else { 15 }
    $folder = Join-Path $root.FullName $Case
    $files = @(Get-ChildItem -LiteralPath $folder -File)
    $ext = if ($audioOnly) { '.m4a' } else { '.mp4' }
    if ($files.Count -ne 1 -or $files[0].Extension -ne $ext) { throw "Expected one $ext in $Case." }
    $inputOptions = @('-protocol_whitelist','file','-f','mov','-i',$files[0].FullName)
    $fields = 'stream=index,id,codec_name,start_pts,time_base,nb_frames,sample_rate,channels:stream_tags=handler_name:stream_disposition=default:packet=stream_index,pts,dts,duration,data_hash'
    $metadata = & $probe -v error -read_intervals '%+#4097' -show_data_hash sha256 -show_entries $fields -of json @inputOptions | ConvertFrom-Json
    if ($LASTEXITCODE -or $metadata.packets.Count -gt 4096) { throw "Probe failed in $Case." }
    $withDiscord = $Case.StartsWith('mix')
    $mask = if ($warm -or $audioOnly) { 7 } elseif ($withDiscord) { [int]$Case.Substring(3) } else { [int]$Case }
    $members = @(foreach ($n in 0..2) {
        if (($mask -band (1 -shl $n)) -and ($n -ne 2 -or $withDiscord)) { $n }
    })
    $tracks = @(
        if ($audioOnly) { [array]::IndexOf($names,$Case) }
        else {
            -1
            if ($members.Count -ge 2) { 3 }
            foreach ($n in 0..2) { if ($mask -band (1 -shl $n)) { $n } }
        }
    )
    if ($metadata.streams.Count -ne $tracks.Count) { throw "Wrong stream count in $Case." }
    # Zero anchors every range to the expected flash time. Include both
    # channels in the same interval to compare every pair of sources.
    $min = @(0)*3
    $max = @(0)*3
    $minSeek = @(0)*3
    $maxSeek = @(0)*3
    $foreign = 0.0
    for ($i=0;$i -lt $tracks.Count;$i++) {
        $track = $tracks[$i]
        $video = $track -eq -1
        $s = $metadata.streams[$i]
        $mix = $track -eq 3
        $label = if ($video) { 'VideoHandler' } elseif ($mix) { 'Playback Mix' } else { $names[$track] }
        if ($s.index -ne $i -or [int]$s.id -ne $i+1 -or $s.tags.handler_name -cne $label -or
            $s.disposition.default -ne [int]($video -or $i -eq [int](!$audioOnly))) {
            throw "Unexpected label or disposition for $Case $label."
        }
        if ($video) {
            if ($s.codec_name -ne 'h264' -or $s.time_base -ne '1/10000000') { throw 'Unexpected video configuration.' }
            $step = 800
            $offset = 0
        } else {
            if ($s.codec_name -ne 'aac' -or $s.sample_rate -ne 48000 -or $s.channels -ne 2 -or $s.time_base -ne '1/48000') {
                throw "Unexpected AAC configuration for $Case $label."
            }
            $step = 1024
            # The mix starts at the latest participating input, 144 samples apart.
            $clock = if ($mix) { $members[-1] } else { $track }
            $tones = if ($mix) { $hz[$members] } else { $hz[$track] }
            $offset = ((144*$clock - 48000*$sourceStart)%1024+1024)%1024
        }
        $expected = [math]::Floor(($seconds*48000-$offset)/$step)
        $origin = if ($audioOnly) {0} else {$offset}
        $packets = @($metadata.packets.Where({$_.stream_index -eq $i}))
        if ($s.start_pts -ne $origin -or [int]$s.nb_frames -ne $expected -or $packets.Count -ne $expected) {
            throw "Unexpected packet grid in $Case $label."
        }
        $scale = if ($video) {0.0048} else {1.0}
        for ($k=0;$k -lt $packets.Count;$k++) {
            $p = $packets[$k]
            if ($p.pts -ne $p.dts -or [math]::Round($p.pts*$scale) -ne $origin+$k*$step -or
                [math]::Round($p.duration*$scale) -ne $step) { throw "Bad packet clock in $Case $label." }
        }
        if ($Case -eq '7') { $hashes[$label] = $packets.data_hash }
        if (!$Realtime -and $Case -eq 'mix7' -and !$mix -and
            (Compare-Object $hashes[$label] $packets.data_hash -SyncWindow 0)) {
            throw "Discord mix preference changed the original $label packets."
        }
        if ($audioOnly -and (Compare-Object $hashes[$label] $packets.data_hash -SyncWindow 0)) {
            throw "F9 payloads differ for $Case."
        }
        $full = Read-MarkerTrack $i $video
        $marks = @(48000,288000,528000 | ForEach-Object { $_ - $offset })
        if ($video) {
            if ($full.Length -ne $expected) { throw "Short video in $Case." }
            for ($k=0;$k -lt $expected;$k++) {
                if (($full[$k] -ge 200) -ne ($k%300 -in (60..65))) { throw "Unexpected flash in $Case at $k." }
            }
        } else {
            if ($full.Length -ne 4*$step*$expected) { throw "Short PCM in $Case $label." }
            $scan = [ReplayMarker]::Scan($full,[int[]]$tones,$marks)
            $foreign = [math]::Max($foreign,$scan[0])
            foreach ($j in 0..2) {
                $min[$j] = [math]::Min([double]$min[$j],[math]::Min($scan[2*$j+1],$scan[2*$j+2]))
                $max[$j] = [math]::Max([double]$max[$j],[math]::Max($scan[2*$j+1],$scan[2*$j+2]))
            }
        }
        foreach ($j in 0..2) {
            $chunk = Read-MarkerTrack $i $video ($origin+$marks[$j]-7200)
            if ($video) {
                $frame=0
                while ($frame -lt $chunk.Length -and $chunk[$frame] -lt 200) { $frame++ }
                if ($frame -eq $chunk.Length -or [math]::Abs($frame-9) -gt 1) { throw "Wrong seek flash for $Case." }
                $minSeek[$j] = [math]::Min([double]$minSeek[$j],800*($frame-9))
                $maxSeek[$j] = [math]::Max([double]$maxSeek[$j],800*($frame-9))
            } else {
                $scan = [ReplayMarker]::Scan($chunk,[int[]]$tones,@(7200))
                $foreign = [math]::Max($foreign,$scan[0])
                $minSeek[$j] = [math]::Min([double]$minSeek[$j],[math]::Min($scan[1],$scan[2]))
                $maxSeek[$j] = [math]::Max([double]$maxSeek[$j],[math]::Max($scan[1],$scan[2]))
            }
        }
    }
    $worst = (0..2 | ForEach-Object { $max[$_] - $min[$_] } | Measure-Object -Maximum).Maximum
    $worstSeek = (0..2 | ForEach-Object { $maxSeek[$_] - $minSeek[$_] } | Measure-Object -Maximum).Maximum
    if ($worst -gt 2400 -or $worstSeek -gt 2400) { throw "Skew over 50 ms in $Case." }
    [pscustomobject]@{Case=$Case; Streams=$tracks.Count; MaxSkewMs=$worst/48; MaxSeekMs=$worstSeek/48; ForeignRatio=$foreign}
}

foreach ($case in @('warm','0','1','2','3','4','5','6','7','mix5','mix6','mix7') + $names) {
    Test-MarkerCase $case
}
