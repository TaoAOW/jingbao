param([string]$Tools="$PSScriptRoot\.cache\command-line-tools")
$ErrorActionPreference = 'Stop'
if (!(Test-Path -LiteralPath "$Tools\bin\hvigorw.bat")) { throw "Pass -Tools with the root of the extracted HarmonyOS Command Line Tools 6.1.1." }
$Tools=(Resolve-Path -LiteralPath $Tools).Path
$stage=Join-Path ([IO.Path]::GetTempPath()) ('ShapezHap-'+[Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $stage | Out-Null
Copy-Item -Path "$PSScriptRoot\harmony\*" -Destination $stage -Recurse
$drive=$null
if ($Tools -cmatch '[^\x00-\x7F]') {
    $drive=@('S:','T:','U:','V:','X:','Y:','Z:') | Where-Object { !(Test-Path -LiteralPath "$_\") -and !(Get-PSDrive -Name $_[0] -ErrorAction SilentlyContinue) } | Select-Object -First 1
    if (!$drive) {throw "No unused drive letter for SDK path"}
    subst.exe $drive $Tools
    if ($LASTEXITCODE) {throw "SDK mapping failed"}
    $Tools=$drive
}
Push-Location $stage
try {
    & "$Tools\bin\ohpm.bat" install
    if ($LASTEXITCODE) { throw "ohpm failed" }
    & "$Tools\bin\hvigorw.bat" --mode module -p product=default -p module=entry@default -p buildMode=debug assembleHap --no-daemon
    if ($LASTEXITCODE) { throw "hvigor failed" }
    $hap=Get-ChildItem -Path "$stage\entry\build\default\outputs\default" -Filter '*-unsigned.hap' -File | Select-Object -First 1
    if(!$hap){throw "No unsigned HAP in build output"}
    Copy-Item -LiteralPath $hap.FullName -Destination "$PSScriptRoot\shapez-unsigned.hap"
    Get-Item "$PSScriptRoot\shapez-unsigned.hap" | Select-Object FullName,Length
} finally {
    Pop-Location
    if ($drive) {subst.exe $drive /D}
    $resolved=(Resolve-Path -LiteralPath $stage).Path
    if(([IO.Path]::GetDirectoryName($resolved) -eq [IO.Path]::GetTempPath().TrimEnd('\')) -and ([IO.Path]::GetFileName($resolved) -match '^ShapezHap-[a-f0-9]{32}$')) {Remove-Item -LiteralPath $resolved -Recurse -Force}
}

