# Run from the repository root, with the same SDK as the editor build.
# Generate local test media only. No microphone or capture session is used.
$ErrorActionPreference = 'Stop'
$previous = $env:KERWHAM_EDITOR_SAMPLE
$directory = Join-Path ([IO.Path]::GetTempPath()) ("Kerwham editor " + [guid]::NewGuid())
$sample = Join-Path $directory 'test pattern.mp4'
$ffmpeg = Join-Path $env:KERWHAM_FFMPEG 'bin\ffmpeg.exe'
New-Item -ItemType Directory -Path $directory -ErrorAction Stop | Out-Null
try {
    # Ten seconds, 600 pictures, one playback-only track and four originals.
    # The two voice markers never overlap. Each waveform has a different peak.
    $inputs = @('-v','error','-n','-nostdin','-f','lavfi','-i','testsrc2=size=640x360:rate=60:duration=10')
    foreach ($sound in @(
        'anullsrc=r=48000:cl=stereo:d=10',
        'sine=frequency=300:r=48000:d=10,volume=0.4',
        'sine=frequency=500:r=48000:d=1.5,volume=3,apad=whole_dur=10',
        'sine=frequency=700:r=48000:d=1.5,volume=2,adelay=1900:all=1,apad=whole_dur=10',
        'sine=frequency=900:r=48000:d=10,volume=4'
    )) {
        $inputs += @('-f','lavfi','-i',$sound)
    }
    $streams = @('-map','0:v','-c:v','libx264','-preset','veryfast','-g','60','-bf','0','-sc_threshold','0',
        '-c:a','aac','-ac','2','-ar','48000','-disposition:a:0','default')
    $labels = @('Playback Mix','Game','Microphone','Discord','App 1 - Music.exe')
    for ($n=0; $n -lt $labels.Count; $n++) {
        $streams += @('-map',"$($n+1):a","-metadata:s:a:$n","handler_name=$($labels[$n])")
    }
    & $ffmpeg @inputs @streams $sample
    if ($LASTEXITCODE -ne 0) { throw 'Could not create the disposable editor sample.' }
    $before = (Get-FileHash -LiteralPath $sample).Hash
    $env:KERWHAM_EDITOR_SAMPLE = $sample
    cargo test --release --locked --bin kerwham-editor -- --include-ignored --nocapture --test-threads=1
    if ($LASTEXITCODE -ne 0) { throw 'Editor tests failed.' }
    if ((Get-FileHash -LiteralPath $sample).Hash -ne $before) { throw 'Original sample changed.' }
} finally {
    $env:KERWHAM_EDITOR_SAMPLE = $previous
    if (Test-Path -LiteralPath $sample) { Remove-Item -LiteralPath $sample }
    [IO.Directory]::Delete($directory)
}
