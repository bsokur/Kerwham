#requires -Version 7.0
# Render the same pixel-aligned K as src/desktop/tray.rs at each native size.
[CmdletBinding(PositionalBinding = $false)]
param([Parameter(Mandatory)] [string] $Destination)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (![IO.Path]::IsPathFullyQualified($Destination) -or [IO.Path]::GetExtension($Destination) -ne '.ico') {
    throw 'Supply a full path for a new .ico file.'
}

$sizes = 16,20,24,32,48,64,128,256
$data = [IO.MemoryStream]::new()
$writer = [IO.BinaryWriter]::new($data)
try {
    $writer.Write([uint16]0)
    $writer.Write([uint16]1)
    $writer.Write([uint16]$sizes.Count)
    $offset = 6 + 16 * $sizes.Count
    foreach ($side in $sizes) {
        # ICO directory entries encode 256 as zero. Each DIB contains a
        # bottom-up BGRA image and a 1-bit AND mask with DWORD-aligned rows.
        $stride = (($side + 31) -shr 5) * 4
        $mask = [byte[]]::new($side * $stride)
        $length = 40 + 4 * $side * $side + $mask.Length
        $writer.Write([byte]($side -band 255))
        $writer.Write([byte]($side -band 255))
        $writer.Write([uint16]0)
        $writer.Write([uint16]1)
        $writer.Write([uint16]32)
        $writer.Write([uint32]$length)
        $writer.Write([uint32]$offset)
        $next = $data.Position
        $data.Position = $offset
        $writer.Write([int]40)
        $writer.Write([int]$side)
        $writer.Write([int](2 * $side))
        $writer.Write([uint16]1)
        $writer.Write([uint16]32)
        $writer.Write([byte[]]::new(24)) # BI_RGB and default fields

        $stem = [Math]::Floor($side / 5)
        $corner = [Math]::Floor($side / 6)
        $joint = $side -shr 1
        for ($row = 0; $row -lt $side; $row++) {
            $edge = [Math]::Min($row, $side - 1 - $row)
            $diagonal = $joint + ($joint -shr 1) - $edge
            for ($x = 0; $x -lt $side; $x++) {
                if ([Math]::Min($x, $side - 1 - $x) + $edge -lt $corner) {
                    $index = $row * $stride + ($x -shr 3)
                    $mask[$index] = $mask[$index] -bor (0x80 -shr ($x % 8))
                    $writer.Write([int]0)
                } elseif ($edge -ge $stem -and (($x -ge $stem -and $x -lt 2 * $stem) -or
                        ($x -ge $diagonal -and $x -lt $diagonal + $stem))) {
                    $writer.Write([int]0xff58f5b5)
                } else {
                    $writer.Write([int]0xff15171c)
                }
            }
        }
        $writer.Write($mask)
        $offset += $length
        $data.Position = $next
    }
    $file = [IO.File]::Open($Destination, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    try { $data.WriteTo($file) } finally { $file.Dispose() }
} finally {
    $writer.Dispose()
}
