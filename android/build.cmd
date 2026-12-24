@echo off
setlocal
rem Run from repository root: android\build.cmd "JDK directory" "Android build-tools directory" "android.jar" "ZXing jar"
if "%~4"=="" exit /b 2
set "JAVA_HOME=%~1"
set "BT=%~2"
set "PLATFORM=%~3"
set "ZXING=%~4"
set "PATH=%JAVA_HOME%\bin;%PATH%"
set "OUT=%CD%\target\android-native-build"
if exist "%OUT%\classes" rmdir /s /q "%OUT%\classes"
if exist "%OUT%\dex" rmdir /s /q "%OUT%\dex"
mkdir "%OUT%\classes" || exit /b 1
mkdir "%OUT%\dex" || exit /b 1
if not exist "%OUT%\gen" mkdir "%OUT%\gen"
"%BT%\aapt2.exe" compile --dir android\res -o "%OUT%\resources.zip" || exit /b 1
"%BT%\aapt2.exe" link -I "%PLATFORM%" -A android\assets --manifest android\AndroidManifest.xml --java "%OUT%\gen" -o "%OUT%\unsigned.apk" "%OUT%\resources.zip" || exit /b 1
"%JAVA_HOME%\bin\javac.exe" -encoding UTF-8 -source 8 -target 8 -classpath "%PLATFORM%;%ZXING%" -d "%OUT%\classes" android\src\com\karaoke\mic\*.java "%OUT%\gen\com\karaoke\mic\R.java" || exit /b 1
"%JAVA_HOME%\bin\jar.exe" cf "%OUT%\classes.jar" -C "%OUT%\classes" . || exit /b 1
call "%BT%\d8.bat" --min-api 26 --lib "%PLATFORM%" --output "%OUT%\dex" "%OUT%\classes.jar" "%ZXING%" || exit /b 1
"%JAVA_HOME%\bin\jar.exe" uf "%OUT%\unsigned.apk" -C "%OUT%\dex" classes.dex || exit /b 1
"%BT%\zipalign.exe" -f -p 4 "%OUT%\unsigned.apk" "%OUT%\aligned.apk" || exit /b 1
if not exist "%USERPROFILE%\.android\debug.keystore" (
 if not exist "%USERPROFILE%\.android" mkdir "%USERPROFILE%\.android"
 "%JAVA_HOME%\bin\keytool.exe" -genkeypair -keystore "%USERPROFILE%\.android\debug.keystore" -storepass android -keypass android -alias androiddebugkey -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=Android Debug,O=Android,C=US" || exit /b 1
)
call "%BT%\apksigner.bat" sign --ks "%USERPROFILE%\.android\debug.keystore" --ks-key-alias androiddebugkey --ks-pass pass:android --key-pass pass:android --out "%OUT%\KaraokeMic.apk" "%OUT%\aligned.apk" || exit /b 1
call "%BT%\apksigner.bat" verify --verbose "%OUT%\KaraokeMic.apk" || exit /b 1
copy /y "%OUT%\KaraokeMic.apk" KaraokeMic.apk >nul || exit /b 1
exit /b 0
