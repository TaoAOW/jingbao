param(
    [string]$Root = (Join-Path $env:LOCALAPPDATA 'ShapezHarmony'),
    [string]$Project = $PSScriptRoot
)
$ErrorActionPreference = 'Stop'
$jdk = Join-Path $Root 'jdk-17.0.21.1+2-jre\bin\java.exe'
$jar = Join-Path $Root 'tools\hap-sign-tool.jar'
$keystore = Join-Path $Root 'signing\debug.p12'
$pwdFile = Join-Path $Root 'signing\debug.dpapi'
$leafCert = Join-Path $Project 'signing\ShapezLocalDebug.cer'
$downloadCert = Join-Path $env:USERPROFILE 'Downloads\ShapezLocalDebug.cer'
$cert = if (Test-Path -LiteralPath $downloadCert) { $downloadCert } else { $leafCert }
$profile = Join-Path $Project 'signing\ShapezLocalDebug.p7b'
$unsigned = Join-Path $Project 'shapez-unsigned.hap'
$out = Join-Path $Project 'shapez-signed.hap'
foreach ($p in @($jdk, $jar, $keystore, $pwdFile, $cert, $profile, $unsigned)) {
    if (!(Test-Path -LiteralPath $p)) { throw "Missing file: $p" }
}
$certText = Get-Content -Raw -LiteralPath $cert
$certBlockCount = ([regex]::Matches($certText, 'BEGIN CERTIFICATE')).Count
if ($certBlockCount -lt 2) {
    throw "A full certificate chain is required. In Edge's Downloads list, click Keep for ShapezLocalDebug.cer and save it to $downloadCert, then run this script again."
}
Write-Host "Using certificate file: $cert ($certBlockCount certificate blocks)"
$stage = Join-Path $env:TEMP ('ShapezSign-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $stage | Out-Null
try {
    $inHap = Join-Path $stage 'shapez-unsigned.hap'
    $certFile = Join-Path $stage 'ShapezLocalDebug.cer'
    $profileFile = Join-Path $stage 'ShapezLocalDebug.p7b'
    $signed = Join-Path $stage 'shapez-signed.hap'
    Copy-Item -LiteralPath $unsigned -Destination $inHap
    Copy-Item -LiteralPath $cert -Destination $certFile
    Copy-Item -LiteralPath $profile -Destination $profileFile
    $pwdSecure = Get-Content -LiteralPath $pwdFile | ConvertTo-SecureString
    $env:SHP_LOCAL = [System.Net.NetworkCredential]::new('', $pwdSecure).Password
    try {
        & $jdk -jar $jar sign-app -mode localSign -keyAlias 'shapezdebug' -keyPwd $env:SHP_LOCAL -appCertFile $certFile -profileFile $profileFile -profileSigned 1 -inFile $inHap -signAlg SHA256withECDSA -keystoreFile $keystore -keystorePwd $env:SHP_LOCAL -outFile $signed -compatibleVersion 12 -signCode 1
        if ($LASTEXITCODE -ne 0) { throw "hap-sign-tool sign-app failed: $LASTEXITCODE" }
        if (!(Test-Path -LiteralPath $signed)) { throw 'Signed HAP was not created.' }
        & $jdk -jar $jar verify-app -inFile $signed -outCertChain (Join-Path $stage 'verify-chain.cer') -outProfile (Join-Path $stage 'verify-profile.p7b')
        if ($LASTEXITCODE -ne 0) { throw "hap-sign-tool verify-app failed: $LASTEXITCODE" }
        Copy-Item -LiteralPath $signed -Destination $out -Force
        $hash = (Get-FileHash -LiteralPath $out -Algorithm SHA256).Hash
        Write-Host ''
        Write-Host "Signed HAP: $out"
        Write-Host "Size: $((Get-Item -LiteralPath $out).Length) bytes"
        Write-Host "SHA-256: $hash"
        Write-Host 'SIGNING_OK'
    } finally {
        Remove-Item Env:SHP_LOCAL -ErrorAction SilentlyContinue
    }
} finally {
    $resolved = Resolve-Path -LiteralPath $stage -ErrorAction SilentlyContinue
    if ($resolved -and ($resolved.Path -match '\\ShapezSign-[0-9a-f]{32}$') -and ([IO.Path]::GetDirectoryName($resolved.Path) -eq [IO.Path]::GetTempPath().TrimEnd('\'))) {
        Remove-Item -LiteralPath $resolved.Path -Recurse -Force
    }
}
