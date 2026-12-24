param(
    [string]$Root = (Join-Path $env:LOCALAPPDATA 'ShapezHarmony'),
    [string]$Project = $PSScriptRoot
)
$ErrorActionPreference = 'Stop'
$jdk = Join-Path $Root 'jdk-17.0.21.1+2-jre\bin\java.exe'
$jar = Join-Path $Root 'tools\hap-sign-tool.jar'
$keystore = Join-Path $Root 'signing\debug.p12'
$pwdFile = Join-Path $Root 'signing\debug.dpapi'
$cert = Join-Path $Project 'signing\ShapezLocalDebug.cer'
$profile = Join-Path $Project 'signing\ArkLauncherDebug.p7b'
$patched = Join-Path $Project 'patched'
$outDir = Join-Path $Project 'signed'
$names = @(
    'core_oss-default-unsigned.hsp',
    'core_internal-default-unsigned.hsp',
    'entry-public-unsigned.hap',
    'runtime-public-unsigned.hap'
)
foreach ($p in @($jdk, $jar, $keystore, $pwdFile, $cert, $profile)) {
    if (!(Test-Path -LiteralPath $p)) { throw "Missing file: $p" }
}
foreach ($n in $names) {
    if (!(Test-Path -LiteralPath (Join-Path $patched $n))) { throw "Missing patched module: $n" }
}
New-Item -ItemType Directory -Path $outDir -Force | Out-Null
$stage = Join-Path $env:TEMP ('ArkSign-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $stage | Out-Null
try {
    $certFile = Join-Path $stage 'ShapezLocalDebug.cer'
    $profileFile = Join-Path $stage 'ArkLauncherDebug.p7b'
    Copy-Item -LiteralPath $cert -Destination $certFile
    Copy-Item -LiteralPath $profile -Destination $profileFile
    $pwdSecure = Get-Content -LiteralPath $pwdFile | ConvertTo-SecureString
    $env:SHP_LOCAL = [System.Net.NetworkCredential]::new('', $pwdSecure).Password
    try {
        foreach ($n in $names) {
            $inStage = Join-Path $stage $n
            $outName = $n -replace '-unsigned\.', '-signed.'
            $outStage = Join-Path $stage $outName
            Copy-Item -LiteralPath (Join-Path $patched $n) -Destination $inStage -Force
            & $jdk -jar $jar sign-app -mode localSign -keyAlias 'shapezdebug' -keyPwd $env:SHP_LOCAL -appCertFile $certFile -profileFile $profileFile -profileSigned 1 -inFile $inStage -signAlg SHA256withECDSA -keystoreFile $keystore -keystorePwd $env:SHP_LOCAL -outFile $outStage -compatibleVersion 24 -signCode 1
            if ($LASTEXITCODE -ne 0) { throw "hap-sign-tool sign-app failed for $n : $LASTEXITCODE" }
            if (!(Test-Path -LiteralPath $outStage)) { throw "Signed module was not created: $n" }
            Copy-Item -LiteralPath $outStage -Destination (Join-Path $outDir $outName) -Force
            Remove-Item -LiteralPath $inStage -Force -ErrorAction SilentlyContinue
            Remove-Item -LiteralPath $outStage -Force -ErrorAction SilentlyContinue
            Write-Host "SIGNED $outName"
        }
    } finally {
        Remove-Item Env:SHP_LOCAL -ErrorAction SilentlyContinue
    }
    Write-Host ''
    Write-Host 'ARK_SIGNING_OK'
} finally {
    $resolved = Resolve-Path -LiteralPath $stage -ErrorAction SilentlyContinue
    if ($resolved -and ($resolved.Path -match '\\ArkSign-[0-9a-f]{32}$') -and ([IO.Path]::GetDirectoryName($resolved.Path) -eq [IO.Path]::GetTempPath().TrimEnd('\'))) {
        Remove-Item -LiteralPath $resolved.Path -Recurse -Force
    }
}
