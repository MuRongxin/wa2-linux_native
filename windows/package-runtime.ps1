[CmdletBinding()]
param([Parameter(Mandatory)][string]$Engine,
      [Parameter(Mandatory)][string]$Dependencies, # runtime binaries; DLL dependencies alongside them
      [Parameter(Mandatory)][string]$Notices,      # third-party notices for this distribution
      [Parameter(Mandatory)][string]$OutDir)
$ErrorActionPreference='Stop'
$OutDir=$ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutDir)
$root=(Resolve-Path "$PSScriptRoot\..").Path
$deps=(Resolve-Path -LiteralPath $Dependencies).Path
$noticePath=(Resolve-Path -LiteralPath $Notices).Path
foreach ($n in 'SDL2.dll','freetype.dll','ffmpeg.exe','ffprobe.exe') {
    if (!(Test-Path -LiteralPath (Join-Path $deps $n) -PathType Leaf)){throw "Missing $n"}
}
if (Test-Path -LiteralPath $OutDir){throw 'Choose a new empty destination.'}
$out=[IO.Directory]::CreateDirectory($OutDir).FullName
$bin=[IO.Directory]::CreateDirectory((Join-Path $out 'runtime')).FullName
Copy-Item -LiteralPath $Engine -Destination "$bin\wa2-native.exe"
Get-ChildItem -LiteralPath $deps -File | Where-Object { $_.Extension -eq '.dll' -or $_.Name -in 'ffmpeg.exe','ffprobe.exe','dwebp.exe' } | ForEach-Object {Copy-Item -LiteralPath $_.FullName -Destination $bin}
Copy-Item -LiteralPath "$root\fonts" -Destination $bin -Recurse
Copy-Item -LiteralPath $noticePath -Destination "$bin\notices" -Recurse
& "$PSScriptRoot\build-launchers.ps1" -OutDir $out
Copy-Item -LiteralPath "$PSScriptRoot\README.md" -Destination "$out\Windows-README.md"
