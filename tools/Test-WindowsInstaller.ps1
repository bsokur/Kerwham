#requires -Version 7.3
# Use a trusted local build from New-WindowsInstaller.ps1 -IsolatedTest.
# Supply its hash, the matching portable ZIP and the full shared FFmpeg 7z.
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string] $Installer,
    [Parameter(Mandatory)] [ValidatePattern('^[0-9A-Fa-f]{64}$')] [string] $ExpectedSha256,
    [Parameter(Mandatory)] [string] $Zip,
    [Parameter(Mandatory)] [string] $Archive
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$target = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\target'))
$scratch = Join-Path $target "Install β $([guid]::NewGuid().ToString('N'))"
$profileDir = Join-Path $scratch 'Profile'
$setup = Join-Path $scratch 'KerwhamTestSetup.exe'
$archiveCopy = Join-Path $scratch 'ffmpeg-9.1-full_build-shared.7z'
$shortcut = Join-Path $scratch 'Kerwham.lnk'
$app = Join-Path $scratch 'App'
$editor = Join-Path $app 'kerwham-editor.exe'
$uninstaller = Join-Path $app 'unins000.exe'
$silent = @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART')
$install = $silent + @('/SP-', "/DIR=$app")

function Invoke-InstallerCheck([string]$Exe, [string[]]$Options, [int]$Expected = 0) {
    $start = [Diagnostics.ProcessStartInfo]::new($Exe)
    $start.WorkingDirectory = $scratch
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.WindowStyle = 'Hidden'
    $start.Environment.Clear()
    $start.Environment['SystemRoot'] = $start.Environment['WINDIR'] = $env:SystemRoot
    $start.Environment['PATH'] = Join-Path $env:SystemRoot 'System32'
    foreach ($key in 'TEMP','TMP','APPDATA','LOCALAPPDATA','USERPROFILE') {
        $start.Environment[$key] = $profileDir
    }
    foreach ($option in $Options) { $start.ArgumentList.Add($option) }
    $child = [Diagnostics.Process]::Start($start)
    try {
        if (!$child.WaitForExit(180000)) {
            $child.Kill($true)
            $child.WaitForExit()
            throw "Timeout running $Exe."
        }
        if ($child.ExitCode -ne $Expected) {
            throw "$Exe returned $($child.ExitCode), expected $Expected."
        }
    } finally { $child.Dispose() }
}

function Invoke-IsolatedUninstall([switch] $KeepUserFile) {
    Invoke-InstallerCheck $uninstaller $silent
    # The original process exits before Inno's helper removes unins000.exe.
    # Wait for the actual files to disappear, without deleting them ourselves.
    $deadline = [DateTime]::UtcNow.AddSeconds(15)
    while ([IO.File]::Exists($uninstaller) -or [IO.File]::Exists($shortcut) -or
        (!$KeepUserFile -and [IO.Directory]::Exists($app))) {
        if ([DateTime]::UtcNow -ge $deadline) { throw 'Uninstall did not finish.' }
        Start-Sleep -Milliseconds 100
    }
}

function Assert-InstalledPayload {
    foreach ($name in $shortcut, $uninstaller, (Join-Path $app 'Kerwham.ico')) {
        if (![IO.File]::Exists($name)) { throw "Missing $name." }
    }
    $beta = [IO.Compression.ZipFile]::OpenRead((Get-Item -LiteralPath $Zip).FullName)
    try {
        foreach ($entry in $beta.Entries) {
            $name = $entry.FullName.Replace('\','/')
            if ($name -cnotmatch '^Kerwham-Beta-x64/(kerwham(-editor)?\.exe|Kerwham-source\.zip|licenses/[\w/.-]+\.(txt|html))$') {
                continue
            }
            $path = Join-Path $app $Matches[1]
            $stream = $entry.Open()
            try { $hash = (Get-FileHash -InputStream $stream).Hash }
            finally { $stream.Dispose() }
            if ((Get-FileHash -LiteralPath $path).Hash -ne $hash) { throw "Wrong payload $name." }
        }
    } finally { $beta.Dispose() }
    foreach ($name in 'kerwham.exe','kerwham-editor.exe','Kerwham-source.zip','licenses\INDEX.txt') {
        if (![IO.File]::Exists((Join-Path $app $name))) { throw "Missing $name." }
    }
    # Checks all nine pinned media files, then exercises Precise MP4 and MP3 export.
    Invoke-InstallerCheck $editor '--check-runtime'
}

$null = New-Item -ItemType Directory -Path $scratch
try {
    $null = New-Item -ItemType Directory -Path $profileDir
    [IO.File]::Copy((Get-Item -LiteralPath $Installer).FullName, $setup)
    if ((Get-FileHash -LiteralPath $setup).Hash -ne $ExpectedSha256 -or
        [Diagnostics.FileVersionInfo]::GetVersionInfo($setup).FileDescription.TrimEnd(' ') -cne 'Kerwham Isolated Installer Test') {
        throw 'Supply the verified IsolatedTest build. Never run the public installer here.'
    }

    # Exit 7 is the PrepareToInstall rejection. No downloads or app writes.
    [IO.File]::WriteAllText($archiveCopy, 'invalid archive')
    Invoke-InstallerCheck $setup $install 7
    if ((Test-Path -LiteralPath $app) -or (Test-Path -LiteralPath $shortcut)) {
        throw 'Corrupt media left an installation.'
    }
    [IO.File]::Copy((Get-Item -LiteralPath $Archive).FullName, $archiveCopy, $true)
    Invoke-InstallerCheck $setup $install
    Assert-InstalledPayload

    # Never repair in place. Check a damaged runtime and a user-owned file.
    $probe = Join-Path $app 'ffprobe.exe'
    $clip = Join-Path $app 'Keep my clip.mp4'
    [IO.File]::WriteAllText($clip, 'fixture')
    [IO.File]::AppendAllText($probe, 'damaged')
    Invoke-InstallerCheck $editor '--check-runtime' 1
    Invoke-InstallerCheck $setup $install 7
    Invoke-InstallerCheck $editor '--check-runtime' 1
    Invoke-IsolatedUninstall -KeepUserFile
    if ((Test-Path -LiteralPath $shortcut) -or [IO.File]::ReadAllText($clip) -cne 'fixture' -or
        @(Get-ChildItem -LiteralPath $app -Force).Count -ne 1) {
        throw 'Uninstall did not preserve just the user file.'
    }
    Invoke-InstallerCheck $setup $install 7
    Remove-Item -LiteralPath $clip
    # Start from an absent directory. An uninstaller can leave a directory
    # intact when it existed before installation, even if it is now empty.
    [IO.Directory]::Delete($app, $false)
    Invoke-InstallerCheck $setup $install
    Assert-InstalledPayload
    Invoke-IsolatedUninstall
    if ((Test-Path -LiteralPath $shortcut) -or (Test-Path -LiteralPath $app)) {
        throw 'Clean uninstall left an app or shortcut.'
    }
    'Isolated offline setup, payload checks, damaged media, occupied folder, clip preservation, reinstall and uninstall passed.'
} finally {
    $path = (Resolve-Path -LiteralPath $scratch).ProviderPath
    if ($path -ne $scratch -or [IO.Path]::GetDirectoryName($path) -ne $target -or
        [IO.Path]::GetFileName($path) -notmatch '^Install β [0-9a-f]{32}$' -or
        (Get-Item -LiteralPath $path).Attributes.HasFlag([IO.FileAttributes]::ReparsePoint) -or
        (Get-ChildItem -LiteralPath $path -Recurse -Force -Attributes ReparsePoint)) {
        throw 'Unsafe test cleanup path.'
    }
    # The uninstaller's temporary helper can still hold its completion
    # marker open after the original process returns. Bound cleanup retries.
    $deadline = [DateTime]::UtcNow.AddSeconds(15)
    while (Test-Path -LiteralPath $path) {
        try { Remove-Item -LiteralPath $path -Recurse -Force -ErrorAction Stop }
        catch [IO.IOException] {
            if ([DateTime]::UtcNow -ge $deadline) { throw }
            Start-Sleep -Milliseconds 250
        }
    }
}
