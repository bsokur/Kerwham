#requires -Version 5.1
# Exercise the Windows playback engine separately from the decoded PCM tests.
# JSON lines describe actual player selections and transport, never audible output.
[CmdletBinding()]
param([Parameter(Mandatory)][string] $Directory)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# The .NET Framework in Windows PowerShell supplies the built-in WinRT projection.
if ($PSVersionTable.PSEdition -ne 'Desktop') {
    $shell = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
    & $shell -NoProfile -NonInteractive -File $PSCommandPath -Directory $Directory
    if ($LASTEXITCODE) { throw 'Windows player inspection failed.' }
    return
}

$folder = Get-Item -LiteralPath $Directory
if (!$folder.PSIsContainer -or $folder.PSProvider.Name -ne 'FileSystem' -or
    $folder.FullName.StartsWith('\\') -or [IO.DriveInfo]::new($folder.Root.FullName).DriveType -ne 'Fixed') {
    throw 'Use a local fixture directory on a fixed drive.'
}

function Wait-PlayerState($Session, [string]$State) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while ($Session.PlaybackState -ne $State) {
        if ($timer.Elapsed.TotalSeconds -gt 5) { throw "Playback did not reach $State." }
        Start-Sleep -Milliseconds 10
    }
}

function Test-MarkerSeek($Player, $Item, [int]$Index, [double]$Marker) {
    $session = $Player.PlaybackSession
    # Cross each marker in playback, including Discord's 120 ms source offset.
    $session.Position = [TimeSpan]::FromSeconds($Marker - 0.18)
    $Player.Play()
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $before = $null
    do {
        Start-Sleep -Milliseconds 10
        if ($timer.Elapsed.TotalSeconds -gt 5) { throw "Seek failed at $Marker s." }
        $now = $session.Position.TotalSeconds
        if ($session.PlaybackState -ne 'Playing') { continue }
        if (!$Player.IsMuted -or $Item.AudioTracks.SelectedIndex -ne $Index) {
            throw "Playback selection or mute changed at $Marker s."
        }
        if ($now -ge $Marker - 0.25 -and $now -lt $Marker) { $before = $now }
    } until ($null -ne $before -and $now -ge $Marker + 0.15)
    $Player.Pause()
    Wait-PlayerState $session 'Paused'
    if ($now -gt $Marker + 0.5) { throw "Discontinuous playback at $Marker s." }
    @([Math]::Round($before, 3), [Math]::Round($now, 3)) -join '..'
}

function Test-PlayerFile([string]$Name, [int]$Audio, [double]$Seconds, [double[]]$Markers) {
    $path = Join-Path $folder.FullName "Kerwham-M0b-$Name"
    $video = [int]$Name.EndsWith('.mp4')
    if (!(Test-Path -LiteralPath $path -PathType Leaf)) { throw "Missing $Name." }
    $source = $null
    $player = [Windows.Media.Playback.MediaPlayer,Windows.Media.Playback,ContentType=WindowsRuntime]::new()
    try {
        $player.AutoPlay = $false
        $player.CommandManager.IsEnabled = $false
        $player.IsMuted = $true
        $player.Volume = 0
        if (!$player.IsMuted) { throw 'Player mute unavailable.' }
        $source = [Windows.Media.Core.MediaSource,Windows.Media.Core,ContentType=WindowsRuntime]::CreateFromUri([Uri]$path)
        $item = [Windows.Media.Playback.MediaPlaybackItem,Windows.Media.Playback,ContentType=WindowsRuntime]::new($source)
        $player.Source = $item
        $session = $player.PlaybackSession
        Wait-PlayerState $session 'Paused'
        $duration = $session.NaturalDuration.TotalSeconds
        $list = $item.AudioTracks
        $default = $list.SelectedIndex
        if (!$session.CanSeek -or [Math]::Abs($duration - $Seconds) -gt 0.25 -or
            $item.VideoTracks.Count -ne $video -or $list.Count -ne $Audio -or
            ($Audio -eq 0 -and $default -ne -1) -or ($Audio -gt 0 -and ($default -lt 0 -or $default -ge $Audio))) {
            throw "Unexpected player duration, selection, track count or seek support for $Name."
        }
        $tracks = @($list | ForEach-Object {
            [ordered]@{Id=$_.Id; Label=$_.Label; Name=$_.Name; Bitrate=$_.GetEncodingProperties().Bitrate}
        })
        # Exercise the player's own choice before setting any explicit selection.
        $results = [ordered]@{}
        $indices = @($default)
        for ($i = 0; $i -lt $Audio; $i++) { if ($i -ne $default) { $indices += $i } }
        foreach ($index in $indices) {
            if ($index -ne $default) { $list.SelectedIndex = $index }
            $results[[string]$index] = @(foreach ($marker in $Markers) {
                Test-MarkerSeek $player $item $index $marker
            })
        }
        [ordered]@{File=$Name; Seconds=$duration; Video=$video; Audio=$tracks; DefaultIndex=$default;
            MarkerSeconds=$Markers; PlayedSecondsByIndex=$results} | ConvertTo-Json -Depth 5 -Compress
    } catch {
        throw "$Name inspection failed. $($_.Exception.Message)"
    } finally {
        $player.Dispose()
        if ($null -ne $source) { $source.Dispose() }
    }
}

$library = Get-Item -LiteralPath "$env:SystemRoot\System32\Windows.Media.Playback.MediaPlayer.dll"
[ordered]@{Player=$library.Name; Version=$library.VersionInfo.ProductVersion; Muted=$true} | ConvertTo-Json -Compress
foreach ($mask in 0..7) {
    $count = @(1,2,4 | Where-Object { $mask -band $_ }).Count
    Test-PlayerFile "$mask.mp4" $count 30 @(1,6,11,16,21,26)
}
foreach ($sourceName in 'Game','Microphone','Discord') {
    Test-PlayerFile "$sourceName.m4a" 1 14.976 @(1,6,11)
}
# Five 1,024-sample silent packets precede the first second of Discord.
$lead = 5120.0 / 48000
Test-PlayerFile 'Short.m4a' 1 8 @((1 + $lead), (6 + $lead))
Test-PlayerFile 'Early.m4a' 1 0.98 @(0.25)
