param([Parameter(Mandatory=$true)][string]$Exe)
$ErrorActionPreference='Stop'
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
$Exe=(Resolve-Path $Exe).Path
$p=Start-Process -FilePath $Exe -PassThru
$scope=[System.Windows.Automation.TreeScope]::Descendants
$name=[System.Windows.Automation.AutomationElement]::NameProperty
function Find($root,[string]$label){
    $root.FindFirst($scope,[System.Windows.Automation.PropertyCondition]::new($name,$label))
}
function Click($root,[string]$label){
    $button=Find $root $label
    if(!$button -or !$button.Current.IsEnabled){throw "Missing or disabled: $label"}
    $button.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
    Start-Sleep -Milliseconds 500
}
try {
    $end=(Get-Date).AddSeconds(12)
    do{Start-Sleep -Milliseconds 200;$p.Refresh();$h=$p.MainWindowHandle}while($h -eq [IntPtr]::Zero -and !$p.HasExited -and (Get-Date) -lt $end)
    if($p.HasExited -or $h -eq [IntPtr]::Zero){throw 'Main window unavailable'}
    $main=[System.Windows.Automation.AutomationElement]::FromHandle($h)
    $end=(Get-Date).AddSeconds(10)
    while(!(Find $main 'Conectar por QR') -and (Get-Date) -lt $end){Start-Sleep -Milliseconds 200}
    $before=$main.Current.BoundingRectangle
    Click $main 'Conectar por QR'
    $desktop=[System.Windows.Automation.AutomationElement]::RootElement
    $cond=[System.Windows.Automation.AndCondition]::new([System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ProcessIdProperty,$p.Id),[System.Windows.Automation.PropertyCondition]::new($name,'Conectar app Android'))
    $popup=$desktop.FindAll($scope,$cond)|Where-Object {$_.Current.NativeWindowHandle -ne 0 -and $_.Current.NativeWindowHandle -ne $main.Current.NativeWindowHandle}|Select-Object -First 1
    if(!$popup){throw 'Independent QR HWND unavailable'}
    $after=$main.Current.BoundingRectangle
    $rect=$popup.Current.BoundingRectangle
    if($after.Width -ne $before.Width -or $after.Height -ne $before.Height){throw 'QR resized main window'}
    foreach($label in @('Copiar enlace','Detener Wi-Fi','Cerrar')){
        $button=Find $popup $label
        if(!$button -or !$button.Current.IsEnabled){throw "QR action missing: $label"}
        $b=$button.Current.BoundingRectangle
        if($b.IsEmpty -or $b.Top -lt $rect.Top -or $b.Bottom -gt $rect.Bottom){throw "QR action clipped: $label"}
    }
    $tcp=Get-NetTCPConnection -LocalPort 43822 -State Listen -ErrorAction SilentlyContinue|Where-Object OwningProcess -eq $p.Id|Select-Object -First 1
    if(!$tcp){throw 'LAN HTTP listener absent'}
    $apk=Invoke-WebRequest -UseBasicParsing -Uri "http://$($tcp.LocalAddress):43822/KaraokeMic.apk" -TimeoutSec 5
    $sha=[Security.Cryptography.SHA256]::Create()
    try{$hash=[BitConverter]::ToString($sha.ComputeHash([byte[]]$apk.Content)).Replace('-','')}finally{$sha.Dispose()}
    if($hash -ne (Get-FileHash KaraokeMic.apk).Hash){throw 'Bundled APK mismatch'}
    Write-Output "QR_WINDOW_AND_EMBEDDED_APK=PASS main=$before popup=$rect"
    Click $popup 'Cerrar'
    if(!(Get-NetUDPEndpoint -LocalPort 43822 -ErrorAction SilentlyContinue|Where-Object OwningProcess -eq $p.Id)){throw 'Closing QR stopped LAN'}
    Click $main 'Conectar por QR'
    $popup=$desktop.FindAll($scope,$cond)|Where-Object {$_.Current.NativeWindowHandle -ne 0 -and $_.Current.NativeWindowHandle -ne $main.Current.NativeWindowHandle}|Select-Object -First 1
    Click $popup 'Detener Wi-Fi'
    if(Get-NetUDPEndpoint -LocalPort 43822 -ErrorAction SilentlyContinue|Where-Object OwningProcess -eq $p.Id){throw 'UDP remains'}
    if(Get-NetTCPConnection -LocalPort 43822 -State Listen -ErrorAction SilentlyContinue|Where-Object OwningProcess -eq $p.Id){throw 'TCP remains'}
    Write-Output 'QR_CLOSE_KEEPS_LAN_STOP_RELEASES_PORTS=PASS'
    $settings=$main.FindAll($scope,[System.Windows.Automation.Condition]::TrueCondition)|Where-Object {$_.Current.Name -like 'Configuraci*n' -and $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button}|Select-Object -First 1
    if(!$settings){throw 'Settings missing'}
    $settings.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
    Start-Sleep -Milliseconds 500
    foreach($label in @('Baja latencia Wi-Fi','Mostrar métricas','Ventana flotante')){if(!(Find $main $label)){throw "Settings control missing: $label"}}
    $settings.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
    Start-Sleep -Milliseconds 300
    $mixer=$main.FindAll($scope,[System.Windows.Automation.Condition]::TrueCondition)|Where-Object {$_.Current.Name -like 'Mezclador de micr*fonos' -and $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button}|Select-Object -First 1
    $mixer.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
    Start-Sleep -Milliseconds 500
    if(!(Find $main 'Guardar nombre')){throw 'Mixer card missing'}
    Write-Output 'SETTINGS_AND_MIXER=PASS'
}catch{
    Write-Output ('WINDOWS_FLOW_FAILURE: '+$_.Exception.Message)
    throw
}finally{
    $p.Refresh()
    if(!$p.HasExited){$null=$p.CloseMainWindow();if(!$p.WaitForExit(5000)){Write-Warning 'Candidate did not close via WM_CLOSE; test process cleanup required'}}
}
