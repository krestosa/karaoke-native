$ErrorActionPreference='Stop'
$base=Join-Path $PSScriptRoot 'android-tools'
New-Item -ItemType Directory -Force $base | Out-Null
Set-Location $base
function Fetch($url,$dest,$sha,$algo='SHA256'){
  if(!(Test-Path $dest)){ & curl.exe -L --fail --retry 2 --connect-timeout 15 --max-time 240 -o "$dest.part" $url; if($LASTEXITCODE -ne 0){throw "Download failed: $url"}; Move-Item "$dest.part" $dest -Force }
  if($sha -and (Get-FileHash $dest -Algorithm $algo).Hash -ne $sha){Remove-Item $dest -Force;throw "Bad hash: $dest"}
}
# Resolve official published checksum alongside the current JDK archive.
$jdkUrl='https://aka.ms/download-jdk/microsoft-jdk-17.0.21.1-1-windows-x64.zip'
$sum=(& curl.exe -fsSL --max-time 30 "$jdkUrl.sha256sum.txt" | Out-String)
if($sum -notmatch '(?i)[0-9a-f]{64}'){throw 'Missing JDK checksum'}
$jdkHash=$Matches[0]
$gradleUrl='https://services.gradle.org/distributions/gradle-8.9-bin.zip'
$gradleHash=(& curl.exe -fsSL --max-time 30 "$gradleUrl.sha256" | Out-String).Trim()
if($gradleHash -notmatch '^[a-fA-F0-9]{64}$'){throw 'Missing Gradle checksum'}
if(!(Test-Path 'jdk')){Fetch $jdkUrl 'jdk.zip' $jdkHash; Expand-Archive 'jdk.zip' 'jdk'}
if(!(Test-Path 'gradle')){Fetch $gradleUrl 'gradle.zip' $gradleHash; Expand-Archive 'gradle.zip' 'gradle'}
Write-Output 'JDK and Gradle ready. Run build-android.ps1.'
