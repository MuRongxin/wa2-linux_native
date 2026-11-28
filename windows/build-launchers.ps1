[CmdletBinding()]
param([Parameter(Mandatory)][string]$OutDir)
$ErrorActionPreference='Stop'
$OutDir=$ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutDir)
$compiler = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
if (!(Test-Path -LiteralPath $compiler)) { throw 'Install the Windows .NET Framework 4.x compiler.' }
$dir = [IO.Directory]::CreateDirectory($OutDir).FullName
foreach ($scale in 2,4,8) {
    $exe = Join-Path $dir "WA2-${scale}x.exe"
    & $compiler /nologo /optimize+ /platform:x64 /target:winexe /reference:System.Windows.Forms.dll "/define:TIER$scale" "/out:$exe" "$PSScriptRoot\Launcher.cs"
    if ($LASTEXITCODE) {throw "Launcher compile failed for ${scale}x"}
}
