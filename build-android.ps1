$ErrorActionPreference='Stop'
$base=Join-Path $PSScriptRoot 'android-tools'
Set-Location $base
$sdk=Join-Path $base 'sdk-classic'
New-Item -ItemType Directory -Force "$sdk\platforms","$sdk\build-tools"|Out-Null
function Install-Package($name,$url,$hash,$expected,$dest){
    if(Test-Path (Join-Path $dest $expected)){Get-Item (Join-Path $dest $expected)|Select-Object FullName,Length;return}
    $file="$base\$name.zip"
    if(!(Test-Path $file)){
        & curl.exe -fsSL --retry 2 --max-time 240 -o "$file.part" "https://dl.google.com/android/repository/$url"
        if($LASTEXITCODE -ne 0){throw 'Download failed'}
        Move-Item "$file.part" $file -Force
    }
    if((Get-FileHash $file -Algorithm SHA1).Hash -ne $hash){throw "Hash mismatch: $file"}
    if(!(Test-Path (Join-Path $dest $expected))){
        $temp="$base\unpack-$name"
        if(Test-Path $temp){Remove-Item -LiteralPath $temp -Recurse -Force}
        Expand-Archive -LiteralPath $file -DestinationPath $temp -Force
        $entry=Get-ChildItem $temp -Recurse -File -Filter $expected|Select-Object -First 1
        if(!$entry){throw "Missing $expected"}
        if(Test-Path $dest){Remove-Item -LiteralPath $dest -Recurse -Force}
        Move-Item $entry.Directory.FullName $dest
        if(Test-Path $temp){Remove-Item -LiteralPath $temp -Recurse -Force}
    }
    Get-Item (Join-Path $dest $expected)|Select-Object FullName,Length
}
Install-Package 'platform35' 'platform-35-ext15_r01.zip' 'ce757091f933b7ac646bf197ce8957cc73b95614' 'android.jar' "$sdk\platforms\android-35-ext15"
Install-Package 'build35' 'build-tools_r35_windows.zip' 'af059bb67cf7786f45ee0db85e2d24985df1b4b6' 'aapt2.exe' "$sdk\build-tools\35.0.0"
$env:JAVA_HOME=(Get-ChildItem "$base\jdk" -Directory|Select-Object -First 1).FullName
$env:ANDROID_HOME=$sdk
$env:ANDROID_SDK_ROOT=$sdk
$env:Path="$env:JAVA_HOME\bin;$env:Path"
$gradle="$base\gradle\gradle-8.9\bin\gradle.bat"
Set-Location "$PSScriptRoot\android"
& $gradle --no-daemon assembleDebug
if($LASTEXITCODE -ne 0){throw 'Gradle failed'}
Get-Item .\app\build\outputs\apk\debug\app-debug.apk|Select-Object FullName,Length
