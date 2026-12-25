using Microsoft.UI;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Shapes;
using Microsoft.UI.Xaml.Input;
using Windows.UI;
using Windows.UI.ViewManagement;
using Windows.Graphics;
using Windows.ApplicationModel.DataTransfer;
using System.Runtime.InteropServices;
using WinRT.Interop;
namespace Karaoke;

public sealed class MainWindow : Window
{
    readonly Engine engine=new();
    readonly Microsoft.UI.Dispatching.DispatcherQueueTimer profileTimer,networkTimer;
    readonly System.Net.NetworkInformation.NetworkAddressChangedEventHandler networkChanged;
    bool profileSaving,profileDirty;
    readonly Grid root=new();
    readonly TitleBar titleBar=new(){Title="Karaoke"};
    readonly Wave wave=new();
    readonly PlayingCard playing=new();
    readonly NowPlaying media;
    byte[] mediaJson=System.Text.Encoding.UTF8.GetBytes("{}");
    readonly Button settingsButton, micButton, qrButton, mixerButton, fullscreenButton;
    RectInt32 restoreBounds;
    OverlappedPresenter? normalPresenter;
    bool fullscreen,floating,wasMaximized;
    bool inTick,moving;
    readonly float[] waveSamples=new float[512];
    long lastWaveTick,lastUiTick;
    const uint EnterSizeMove=0x0231,ExitSizeMove=0x0232,MovingMessage=0x0216,SizingMessage=0x0214;
    Button? hoveredButton;
    [StructLayout(LayoutKind.Sequential)] struct CursorPoint{public int X,Y;}
    [DllImport("user32.dll")] static extern bool GetCursorPos(out CursorPoint p);
    [DllImport("user32.dll")] static extern bool ScreenToClient(IntPtr h,ref CursorPoint p);
    [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(CursorPoint p);
    [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr h,uint flags);
    readonly SubclassProc nativeProc;
    const uint TimerMessage=0x0113;
    const nuint TimerId=0x4B52;
    readonly TextBlock metrics=new(){FontSize=11,HorizontalAlignment=HorizontalAlignment.Center,Visibility=Visibility.Collapsed};
    readonly UISettings system=new();
    readonly IntPtr hwnd;
    Snapshot snapshot=new();
    bool showMetrics,closed,settingsOpen,mixerOpen;
    bool fast=true,audioErrorReported;
    Flyout? settingsFlyout,mixerFlyout;
    Window? qrWindow;
    ContentDialog? dialog;
    StackPanel? mixerCards;
    readonly Dictionary<ulong,Card> cards=new();
    [DllImport("shell32.dll",CharSet=CharSet.Unicode)] static extern IntPtr ExtractIconW(IntPtr instance,string file,uint index);
    [DllImport("user32.dll")] static extern bool DestroyIcon(IntPtr icon);
    [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("dwmapi.dll")] static extern int DwmSetWindowAttribute(IntPtr hwnd,int attribute,ref int value,int size);
    [DllImport("user32.dll",EntryPoint="GetWindowLongPtrW")] static extern IntPtr GetWindowLongPtr(IntPtr hwnd,int n);
    [DllImport("user32.dll",EntryPoint="SetWindowLongPtrW")] static extern IntPtr SetWindowLongPtr(IntPtr hwnd,int n,IntPtr v);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr hwnd,IntPtr after,int x,int y,int cx,int cy,uint flags);
    [UnmanagedFunctionPointer(CallingConvention.Winapi)] delegate IntPtr SubclassProc(IntPtr h,uint msg,nuint w,IntPtr l,nuint id,nuint data);
    [DllImport("comctl32.dll")] [return:MarshalAs(UnmanagedType.Bool)] static extern bool SetWindowSubclass(IntPtr h,SubclassProc proc,nuint id,nuint data);
    [DllImport("comctl32.dll")] [return:MarshalAs(UnmanagedType.Bool)] static extern bool RemoveWindowSubclass(IntPtr h,SubclassProc proc,nuint id);
    [DllImport("comctl32.dll")] static extern IntPtr DefSubclassProc(IntPtr h,uint msg,nuint w,IntPtr l);
    [DllImport("user32.dll")] static extern nuint SetTimer(IntPtr h,nuint id,uint interval,IntPtr callback);
    [DllImport("user32.dll")] static extern bool KillTimer(IntPtr h,nuint id);
    public MainWindow(){
        Title="Karaoke";
        profileTimer=DispatcherQueue.CreateTimer();profileTimer.Interval=TimeSpan.FromMilliseconds(350);profileTimer.IsRepeating=false;
        profileTimer.Tick+=async(_,_)=>{
            if(closed||profileSaving||!profileDirty)return;
            profileSaving=true;profileDirty=false;
            try{
                var r=await Task.Run(Engine.FlushProfiles);
                if(!r.Ok&&!closed)await Error(r.Error??"No se pudo guardar la sensibilidad. Vuelve a ajustar el control para reintentar.");
            }finally{profileSaving=false;if(!closed&&profileDirty){profileTimer.Stop();profileTimer.Start();}}
        };
        networkTimer=DispatcherQueue.CreateTimer();networkTimer.Interval=TimeSpan.FromMilliseconds(750);networkTimer.IsRepeating=false;
        networkTimer.Tick+=async(_,_)=>{
            if(closed||!snapshot.Lan)return;
            var r=engine.RecheckLAN();
            if(!r.Changed)return;
            qrWindow?.Close();
            Refresh();
            if(r.Ok){
                engine.Media(mediaJson);
                await Error("Cambió la dirección de la PC. El servidor Wi-Fi se reinició con una clave nueva. Escanea el nuevo QR.");
            }else await Error("Wi-Fi detenido por cambio de red. "+r.Error+" Vuelve a conectar por QR.");
        };
        var dispatcher=DispatcherQueue;
        networkChanged=(_,_)=>dispatcher.TryEnqueue(()=>{if(!closed){networkTimer.Stop();networkTimer.Start();}});
        var shell=new Grid();shell.RowDefinitions.Add(new RowDefinition{Height=GridLength.Auto});shell.RowDefinitions.Add(new RowDefinition{Height=new GridLength(1,GridUnitType.Star)});
        shell.Children.Add(titleBar);Grid.SetRow(root,1);shell.Children.Add(root);Content=shell;
        ExtendsContentIntoTitleBar=true;SetTitleBar(titleBar);
        hwnd=WindowNative.GetWindowHandle(this);
        var app=AppWindow;
        // Load the icon embedded in the single-file executable itself.
        var icon=ExtractIconW(IntPtr.Zero,Environment.ProcessPath!,0);
        if(icon!=IntPtr.Zero&&icon!=new IntPtr(1)){
            try{app.SetIcon(Microsoft.UI.Win32Interop.GetIconIdFromIcon(icon));}
            finally{DestroyIcon(icon);}
        }
        normalPresenter=app.Presenter as OverlappedPresenter;
        if(normalPresenter is not null){normalPresenter.IsAlwaysOnTop=false;normalPresenter.IsResizable=true;normalPresenter.IsMaximizable=true;normalPresenter.IsMinimizable=true;}
        app.IsShownInSwitchers=true;
        nativeProc=NativeWindowProc;
        SystemBackdrop=new MicaBackdrop{Kind=Microsoft.UI.Composition.SystemBackdrops.MicaKind.Base};
        CompactSize();
        root.Padding=new Thickness(22,8,22,19);
        root.RowDefinitions.Add(new RowDefinition{Height=new GridLength(1,GridUnitType.Star)});
        root.RowDefinitions.Add(new RowDefinition{Height=GridLength.Auto});
        root.RowDefinitions.Add(new RowDefinition{Height=GridLength.Auto});
        root.RowDefinitions.Insert(0,new RowDefinition{Height=GridLength.Auto});
        root.Children.Add(playing);
        Grid.SetRow(wave,1);root.Children.Add(wave);
        Grid.SetRow(metrics,2);root.Children.Add(metrics);
        var controls=new Grid{HorizontalAlignment=HorizontalAlignment.Center,Height=72,Width=282};
        controls.ColumnDefinitions.Add(new ColumnDefinition{Width=new GridLength(100)});
        controls.ColumnDefinitions.Add(new ColumnDefinition{Width=new GridLength(82)});
        controls.ColumnDefinitions.Add(new ColumnDefinition{Width=new GridLength(100)});
        settingsButton=IconButton("\uE713","Configuración",40,18);
        qrButton=IconButton("\uED14","Conectar por QR",40,18);
        var left=new StackPanel{Orientation=Orientation.Horizontal,Spacing=4,HorizontalAlignment=HorizontalAlignment.Right,VerticalAlignment=VerticalAlignment.Center,Margin=new Thickness(0,0,4,0)};
        left.Children.Add(settingsButton);left.Children.Add(qrButton);Grid.SetColumn(left,0);controls.Children.Add(left);
        micButton=IconButton("\uE720","Activar micrófono de PC",64,26);micButton.CornerRadius=new CornerRadius(32);
        Grid.SetColumn(micButton,1);controls.Children.Add(micButton);
        var right=new StackPanel{Orientation=Orientation.Horizontal,Spacing=4,HorizontalAlignment=HorizontalAlignment.Left,VerticalAlignment=VerticalAlignment.Center,Margin=new Thickness(4,0,0,0)};
        mixerButton=IconButton("\uE767","Mezclador de micrófonos",40,19);
        fullscreenButton=IconButton("\uE740","Pantalla completa",40,18);
        right.Children.Add(fullscreenButton);right.Children.Add(mixerButton);
        Grid.SetColumn(right,2);controls.Children.Add(right);Grid.SetRow(controls,3);root.Children.Add(controls);
        settingsButton.Click+=(_,_)=>OpenSettings();
        mixerButton.Click+=(_,_)=>OpenMixer();
        qrButton.Click+=async(_,_)=>await OpenQr();
        fullscreenButton.Click+=(_,_)=>ToggleFullscreen();
        var f11=new KeyboardAccelerator{Key=Windows.System.VirtualKey.F11};
        f11.Invoked+=(_,args)=>{if(dialog==null){ToggleFullscreen();args.Handled=true;}};
        root.KeyboardAccelerators.Add(f11);
        micButton.Click+=async(_,_)=>{var r=engine.PC(!snapshot.Pc);if(!r.Ok)await Error(r.Error);Refresh();};
        media=new NowPlaying(DispatcherQueue,track=>{if(!closed){playing.Update(track);mediaJson=track.Json();engine.Media(mediaJson);}});
        _=media.Start();
        system.ColorValuesChanged+=ColorChanged;root.ActualThemeChanged+=(_,_)=>ApplyAccent();
        root.Loaded+=(_,_)=>{
            ApplyAccent();Refresh();
            if(!SetWindowSubclass(hwnd,nativeProc,TimerId,0)||SetTimer(hwnd,TimerId,20,IntPtr.Zero)==0)throw new InvalidOperationException("No se pudo iniciar el reloj de audio.");
        };
        System.Net.NetworkInformation.NetworkChange.NetworkAddressChanged+=networkChanged;
        Closed+=(_,_)=>{closed=true;System.Net.NetworkInformation.NetworkChange.NetworkAddressChanged-=networkChanged;networkTimer.Stop();profileTimer.Stop();var saved=Engine.FlushProfiles();if(!saved.Ok)System.Diagnostics.Debug.WriteLine(saved.Error);qrWindow?.Close();media.Dispose();KillTimer(hwnd,TimerId);RemoveWindowSubclass(hwnd,nativeProc,TimerId);system.ColorValuesChanged-=ColorChanged;engine.Dispose();};
    }
    IntPtr NativeWindowProc(IntPtr h,uint msg,nuint w,IntPtr l,nuint id,nuint data){
        if(msg==EnterSizeMove)moving=true;
        if(msg==ExitSizeMove)moving=false;
        bool timer=msg==TimerMessage&&w==TimerId;
        if(timer||msg==MovingMessage||msg==SizingMessage||msg==ExitSizeMove){
            if(!closed&&!inTick){
                inTick=true;
                try{
                    long now=System.Diagnostics.Stopwatch.GetTimestamp();
                    double elapsed=(now-lastWaveTick)*1000.0/System.Diagnostics.Stopwatch.Frequency;
                    if(elapsed>=12){
                        lastWaveTick=now;
                        wave.Feed(waveSamples,engine.Wave(waveSamples),snapshot.Pc||snapshot.Lan,moving);
                    }
                    // Never do JSON serialization, mixer updates or pointer hit
                    // testing inside the modal drag loop.
                    if(!moving&&(now-lastUiTick)*1000.0/System.Diagnostics.Stopwatch.Frequency>=100){
                        lastUiTick=now;Refresh();
                    }
                }catch(Exception ex){System.Diagnostics.Debug.WriteLine(ex);}finally{inTick=false;}
            }
            if(timer)return IntPtr.Zero;
        }
        return DefSubclassProc(h,msg,w,l);
    }
    void ApplyFloating(){
        if(!fullscreen){
            if(AppWindow.Presenter is OverlappedPresenter p)p.IsAlwaysOnTop=floating;
            AppWindow.IsShownInSwitchers=!floating;
            long old=GetWindowLongPtr(hwnd,-20).ToInt64();
            long next=floating?(old|0x80)&~0x40000L:(old&~0x80L)|0x40000L;
            if(old!=next)SetWindowLongPtr(hwnd,-20,new IntPtr(next));
        }
        // FullScreenPresenter uses a normal HWND, but topmost is an independent
        // z-order policy. Keep the same user preference in both modes.
        SetWindowPos(hwnd,new IntPtr(floating?-1:-2),0,0,0,0,0x0001|0x0002|0x0010|0x0020);
    }
    void CompactSize(){
        var scale=Math.Max(1.0,GetDpiForWindow(hwnd)/96.0);
        var work=DisplayArea.GetFromWindowId(AppWindow.Id,DisplayAreaFallback.Primary).WorkArea;
        int width=(int)(410*scale),height=(int)(325*scale);
        AppWindow.MoveAndResize(new RectInt32(work.X+(work.Width-width)/2,work.Y+(work.Height-height)/2,width,height));
    }
    static Button IconButton(string glyph,string name,double size,double iconSize){
        var b=new Button{Width=size,Height=size,Padding=new Thickness(0),CornerRadius=new CornerRadius(8),HorizontalAlignment=HorizontalAlignment.Center,VerticalAlignment=VerticalAlignment.Center,
            Content=new FontIcon{FontFamily=new FontFamily("Segoe Fluent Icons"),Glyph=glyph,FontSize=iconSize}};
        if(Application.Current.Resources.TryGetValue("SubtleButtonStyle",out var style)&&style is Style subtle)b.Style=subtle;
        b.BorderThickness=new Thickness(0);
        ConfigureIconBrushes(b);
        b.ActualThemeChanged+=(_,_)=>ConfigureIconBrushes(b);
        AutomationProperties.SetName(b,name);ToolTipService.SetToolTip(b,name);
        return b;
    }
    static SolidColorBrush IconFill(Button b,byte alpha){
        byte value=b.ActualTheme==ElementTheme.Light?(byte)0:(byte)255;
        return new SolidColorBrush(Color.FromArgb(alpha,value,value,value));
    }
    static void ConfigureIconBrushes(Button b){
        foreach(var key in new[]{"SubtleButtonBackgroundDisabled","SubtleButtonBorderBrush","SubtleButtonBorderBrushPointerOver","SubtleButtonBorderBrushPressed"})b.Resources[key]=new SolidColorBrush(Colors.Transparent);
        b.Resources["SubtleButtonBackground"]=IconFill(b,b.Width==64?(byte)32:(byte)0);
        b.Resources["SubtleButtonBackgroundPointerOver"]=IconFill(b,b.Width==64?(byte)54:(byte)26);
        b.Resources["SubtleButtonBackgroundPressed"]=IconFill(b,b.Width==64?(byte)70:(byte)38);
        if(b.Tag is not true)b.Background=IconFill(b,b.Width==64?(byte)32:(byte)0);
    }
    void ColorChanged(UISettings sender,object args){DispatcherQueue.TryEnqueue(ApplyAccent);}
    void ApplyAccent(){
        int dark=root.ActualTheme==ElementTheme.Light?0:1;DwmSetWindowAttribute(hwnd,20,ref dark,4);
        AppWindow.TitleBar.ButtonBackgroundColor=Colors.Transparent;AppWindow.TitleBar.ButtonInactiveBackgroundColor=Colors.Transparent;
        AppWindow.TitleBar.ButtonForegroundColor=dark!=0?Colors.White:Colors.Black;
        var accent=system.GetColorValue(UIColorType.Accent);
        var neutral=root.ActualTheme==ElementTheme.Light?Colors.DimGray:Colors.LightGray;
        wave.SetAccent(accent,neutral);
        StyleButtons();
        ApplyHover(hoveredButton,true);
    }
    void StyleButtons(){
        // Native WinUI button styles retain system theme hover/pressed/focus resources.
        micButton.Tag=snapshot.Pc;
        if(snapshot.Pc)micButton.ClearValue(Control.BackgroundProperty);else micButton.Background=IconFill(micButton,32);
        if(snapshot.Pc&&Application.Current.Resources.TryGetValue("AccentButtonStyle",out var value)&&value is Style st)micButton.Style=st;
        else if(Application.Current.Resources.TryGetValue("SubtleButtonStyle",out var subtle)&&subtle is Style ss)micButton.Style=ss;
        else micButton.ClearValue(FrameworkElement.StyleProperty);
        micButton.Width=64;micButton.Height=64;micButton.CornerRadius=new CornerRadius(32);micButton.Padding=new Thickness(0);
        AutomationProperties.SetName(micButton,snapshot.Pc?"Apagar micrófono de PC":"Activar micrófono de PC");
        ToolTipService.SetToolTip(micButton,snapshot.Pc?"Apagar micrófono":"Activar micrófono");
        qrButton.Opacity=snapshot.Lan?1:.82;
        ApplyHover(hoveredButton,true);
    }
    void ApplyHover(Button? next,bool force=false){
        if(!force&&next==hoveredButton)return;
        hoveredButton=next;
        foreach(var b in new[]{settingsButton,qrButton,micButton,fullscreenButton,mixerButton}){
            if(b==micButton&&snapshot.Pc){
                if(b==next)b.Background=new SolidColorBrush(system.GetColorValue(root.ActualTheme==ElementTheme.Light?UIColorType.AccentDark1:UIColorType.AccentLight1));
                else b.ClearValue(Control.BackgroundProperty);
            }else b.Background=IconFill(b,b==micButton?(b==next?(byte)54:(byte)32):(b==next?(byte)26:(byte)0));
        }
    }
    void UpdateHover(){
        Button? next=null;
        if(dialog==null&&!settingsOpen&&!mixerOpen&&GetCursorPos(out var pt)&&GetAncestor(WindowFromPoint(pt),2)==hwnd&&ScreenToClient(hwnd,ref pt)){
            double dpi=GetDpiForWindow(hwnd)/96.0;
            var p=new Windows.Foundation.Point(pt.X/dpi,pt.Y/dpi);
            foreach(var b in new[]{settingsButton,qrButton,micButton,fullscreenButton,mixerButton}){
                var r=b.TransformToVisual((UIElement)Content).TransformBounds(new Windows.Foundation.Rect(0,0,b.ActualWidth,b.ActualHeight));
                if(r.Contains(p)){next=b;break;}
            }
        }
        ApplyHover(next);
    }
    void Refresh(){
        if(closed)return;
        var old=snapshot.Pc;var oldLan=snapshot.Lan;
        snapshot=engine.Snapshot();
        if(old!=snapshot.Pc||oldLan!=snapshot.Lan)StyleButtons();
        if(!oldLan&&snapshot.Lan)engine.Media(mediaJson);
        if(snapshot.Error&&!audioErrorReported){
            audioErrorReported=true;
            var recovery=engine.ExclusiveOutput(false);
            snapshot=engine.Snapshot();StyleButtons();
            if(!recovery.Ok)_=Error(recovery.Error??"No se pudo recuperar la salida. Cambia el dispositivo en Configuración.");
        }else if(!snapshot.Error)audioErrorReported=false;
        if(showMetrics){
            var m=snapshot.Metrics;
            metrics.Text=snapshot.Lan?
                (m.GetValueOrDefault("exclusive_output")!=0?$"Salida exclusiva {m.GetValueOrDefault("output_period_us")/1000.0:0.##} ms · Cola {m.GetValueOrDefault("output")} ms":$"LAN {m.GetValueOrDefault("jitter")} ms · Salida {m.GetValueOrDefault("output")} ms") :
                snapshot.Pc?$"{(m.GetValueOrDefault("pc_exclusive")!=0?"USB exclusivo":m.GetValueOrDefault("pc_native")!=0?"WASAPI nativo":"WASAPI compatible")} · Entrada {m.GetValueOrDefault("pc_input_us")/1000.0:0.##} ms · Salida {m.GetValueOrDefault("pc_output_us")/1000.0:0.##} ms":"Sin entradas activas";
        }
        if(mixerOpen&&mixerCards!=null)RefreshMixer();
        UpdateHover();
    }
    async Task Error(string? message){
        if(dialog!=null||closed)return;
        dialog=new ContentDialog{XamlRoot=root.XamlRoot,Background=PopupMaterial(),Title="Karaoke",Content=message??"No se pudo realizar la acción.",CloseButtonText="Cerrar"};
        try{await dialog.ShowAsync();}finally{dialog=null;}
    }
    static TextBlock Text(string value,double size=13)=>new(){Text=value,FontSize=size,TextWrapping=TextWrapping.Wrap};
    AcrylicBrush PopupMaterial(){
        bool dark=root.ActualTheme!=ElementTheme.Light;
        return new AcrylicBrush{
            TintColor=dark?Color.FromArgb(255,32,32,32):Color.FromArgb(255,249,249,249),
            FallbackColor=dark?Color.FromArgb(255,43,43,43):Color.FromArgb(255,249,249,249),
            TintOpacity=.65,TintLuminosityOpacity=.85
        };
    }
    Flyout FlyoutFor(FrameworkElement content){
        var style=new Style(typeof(FlyoutPresenter));
        style.Setters.Add(new Setter(Control.BackgroundProperty,PopupMaterial()));
        return new Flyout{Content=content,Placement=FlyoutPlacementMode.Top,ShouldConstrainToRootBounds=false,FlyoutPresenterStyle=style};
    }
    void OpenSettings(){
        if(settingsOpen){settingsFlyout?.Hide();return;}
        var d=engine.Devices(refresh:!snapshot.Pc&&!snapshot.Lan);
        var panel=new StackPanel{Width=290,Spacing=10};
        panel.Children.Add(new TextBlock{Text="Configuración",FontSize=17,FontWeight=Microsoft.UI.Text.FontWeights.SemiBold});
        var input=Picker("Micrófono",d.Inputs,d.Input,true);
        var output=Picker("Salida",d.Outputs,d.Output,true);
        panel.Children.Add(input);panel.Children.Add(output);
        var feedback=Text("",11);
        feedback.Visibility=Visibility.Collapsed;
        bool updating=false;
        void Select(){
            if(updating||input.SelectedIndex<0||output.SelectedIndex<0)return;
            var r=engine.Select(input.SelectedIndex,output.SelectedIndex);
            if(!r.Ok){
                updating=true;
                var actual=engine.Devices();
                input.SelectedIndex=actual.Input;output.SelectedIndex=actual.Output;
                updating=false;
            }
            feedback.Text=r.Ok?"Dispositivos actualizados.":r.Error??"No se pudo cambiar el dispositivo.";
            feedback.Visibility=Visibility.Visible;Refresh();
        }
        input.SelectionChanged+=(_,_)=>Select();
        output.SelectionChanged+=(_,_)=>Select();
        panel.Children.Add(feedback);
        var metricSwitch=new ToggleSwitch{Header="Mostrar métricas",IsOn=showMetrics,OnContent="",OffContent=""};
        metricSwitch.Toggled+=(_,_)=>{showMetrics=metricSwitch.IsOn;metrics.Visibility=showMetrics?Visibility.Visible:Visibility.Collapsed;Refresh();};panel.Children.Add(metricSwitch);
        panel.Children.Add(Text("Salida compartida de baja latencia. La música de Windows, USB y Wi-Fi pueden sonar juntos.",11));
        var latency=new ToggleSwitch{Header="Baja latencia Wi-Fi",IsOn=fast,OnContent="",OffContent=""};
        latency.Toggled+=(_,_)=>{fast=latency.IsOn;engine.Fast(fast);};panel.Children.Add(latency);
        var floatingSwitch=new ToggleSwitch{Header="Ventana flotante",IsOn=floating,OnContent="",OffContent=""};
        floatingSwitch.Toggled+=(_,_)=>{floating=floatingSwitch.IsOn;ApplyFloating();};panel.Children.Add(floatingSwitch);
        var scroll=new ScrollViewer{Content=panel,MaxHeight=560,VerticalScrollBarVisibility=ScrollBarVisibility.Auto,HorizontalScrollBarVisibility=ScrollBarVisibility.Disabled};
        settingsFlyout=FlyoutFor(scroll);settingsOpen=true;settingsFlyout.Closed+=(_,_)=>settingsOpen=false;settingsFlyout.ShowAt(settingsButton);
    }
    void ToggleFullscreen(){
        settingsFlyout?.Hide();mixerFlyout?.Hide();qrWindow?.Close();
        if(fullscreen){
            AppWindow.SetPresenter(normalPresenter??OverlappedPresenter.Create());
            fullscreen=false;
            titleBar.Visibility=Visibility.Visible;
            ExtendsContentIntoTitleBar=true;SetTitleBar(titleBar);
            ApplyFloating();
            if(wasMaximized&&AppWindow.Presenter is OverlappedPresenter max)max.Maximize();
            else if(restoreBounds.Width>0)AppWindow.MoveAndResize(restoreBounds);
            ApplyAccent();
        }else{
            var pos=AppWindow.Position;var size=AppWindow.Size;
            restoreBounds=new RectInt32(pos.X,pos.Y,size.Width,size.Height);
            normalPresenter=AppWindow.Presenter as OverlappedPresenter;
            wasMaximized=normalPresenter?.State==OverlappedPresenterState.Maximized;
            // Native FullScreenPresenter requires a normal HWND (not WS_EX_TOOLWINDOW).
            if(normalPresenter!=null)normalPresenter.IsAlwaysOnTop=false;
            AppWindow.IsShownInSwitchers=true;
            long style=GetWindowLongPtr(hwnd,-20).ToInt64();
            SetWindowLongPtr(hwnd,-20,new IntPtr((style&~0x80L)|0x40000L));
            fullscreen=true;
            titleBar.Visibility=Visibility.Collapsed;
            AppWindow.SetPresenter(AppWindowPresenterKind.FullScreen);
            ApplyFloating();
        }
        ((FontIcon)fullscreenButton.Content).Glyph=fullscreen?"\uE73F":"\uE740";
        var name=fullscreen?"Salir de pantalla completa":"Pantalla completa";
        AutomationProperties.SetName(fullscreenButton,name);ToolTipService.SetToolTip(fullscreenButton,name);
    }
    static ComboBox Picker(string label,string[] devices,int selected,bool enabled){
        var cb=new ComboBox{Header=label,HorizontalAlignment=HorizontalAlignment.Stretch,IsEnabled=enabled,MaxWidth=290};
        cb.Items.Add("Predeterminado de Windows");foreach(var name in devices)cb.Items.Add(name);cb.SelectedIndex=Math.Clamp(selected,0,cb.Items.Count-1);return cb;
    }
    async Task OpenQr(){
        if(dialog!=null)return;
        if(qrWindow!=null){qrWindow.Close();return;}
        if(!snapshot.Lan){var r=engine.LAN(true);if(!r.Ok){await Error(r.Error);return;}Refresh();}
        var q=engine.Qr();if(q.Size<=0||q.Bits.Length!=q.Size*q.Size){await Error(q.Error);return;}
        double scale=root.XamlRoot.RasterizationScale;
        double step=Math.Max(1,Math.Floor(280*scale/(q.Size+8)))/scale,side=(q.Size+8)*step;
        var code=new Canvas{Width=side,Height=side,Background=new SolidColorBrush(Colors.White),HorizontalAlignment=HorizontalAlignment.Center};
        var black=new SolidColorBrush(Colors.Black);
        for(int y=0;y<q.Size;y++)for(int x=0;x<q.Size;x++)if(q.Bits[y*q.Size+x]=='1'){var pixel=new Rectangle{Width=step,Height=step,Fill=black};Canvas.SetLeft(pixel,(x+4)*step);Canvas.SetTop(pixel,(y+4)*step);code.Children.Add(pixel);}
        var stack=new StackPanel{Spacing=12,HorizontalAlignment=HorizontalAlignment.Center};
        stack.Children.Add(code);
        stack.Children.Add(new TextBlock{Text="Escanea con la cámara de Android para instalar o conectar Karaoke. Si ya tienes la app, también puedes escanear desde ella.",TextWrapping=TextWrapping.Wrap,FontSize=12,MaxWidth=280,TextAlignment=TextAlignment.Center});
        var panel=new StackPanel{Spacing=12,Width=336};
        panel.Children.Add(new TextBlock{Text="Conectar app Android",FontSize=18,FontWeight=Microsoft.UI.Text.FontWeights.SemiBold});
        panel.Children.Add(stack);
        var buttons=new StackPanel{Orientation=Orientation.Horizontal,Spacing=8,HorizontalAlignment=HorizontalAlignment.Center};
        var copy=new Button{Content="Copiar enlace"};var stop=new Button{Content="Detener Wi-Fi"};var close=new Button{Content="Cerrar"};
        buttons.Children.Add(copy);buttons.Children.Add(stop);buttons.Children.Add(close);panel.Children.Add(buttons);
        // Owned native window, never participates in the main window's layout.
        var popup=new Window{Title="Conectar app Android",SystemBackdrop=new DesktopAcrylicBackdrop()};
        var body=new Grid{Padding=new Thickness(16),RequestedTheme=root.ActualTheme};
        body.Children.Add(new ScrollViewer{Content=panel,VerticalScrollBarVisibility=ScrollBarVisibility.Auto,HorizontalScrollBarVisibility=ScrollBarVisibility.Disabled});popup.Content=body;
        var childHwnd=WindowNative.GetWindowHandle(popup);
        SetWindowLongPtr(childHwnd,-8,hwnd);
        long flags=GetWindowLongPtr(childHwnd,-20).ToInt64();
        SetWindowLongPtr(childHwnd,-20,new IntPtr((flags|0x80L)&~0x40000L));
        var child=popup.AppWindow;
        child.IsShownInSwitchers=false;
        if(child.Presenter is OverlappedPresenter presenter){
            presenter.IsResizable=false;presenter.IsMaximizable=false;presenter.IsMinimizable=false;
            presenter.SetBorderAndTitleBar(true,false);presenter.IsAlwaysOnTop=floating;
        }
        var work=DisplayArea.GetFromWindowId(AppWindow.Id,DisplayAreaFallback.Primary).WorkArea;
        var size=AppWindow.Size;var pos=AppWindow.Position;
        int w=Math.Min(work.Width,(int)Math.Ceiling(380*scale)),h=Math.Min(work.Height,(int)Math.Ceiling(485*scale));
        int popupX=Math.Clamp(pos.X+(size.Width-w)/2,work.X,work.X+work.Width-w);
        int popupY=Math.Clamp(pos.Y+(size.Height-h)/2,work.Y,work.Y+work.Height-h);
        child.MoveAndResize(new RectInt32(popupX,popupY,w,h));
        qrWindow=popup;
        copy.Click+=(_,_)=>{var data=new DataPackage();data.SetText(q.Url);Clipboard.SetContent(data);};
        stop.Click+=async(_,_)=>{var r=engine.LAN(false);Refresh();if(r.Ok)popup.Close();else{popup.Close();await Error(r.Error);}};
        close.Click+=(_,_)=>popup.Close();
        popup.Closed+=(_,_)=>{if(qrWindow==popup)qrWindow=null;};
        popup.Activate();
        child.MoveAndResize(new RectInt32(popupX,popupY,w,h));
    }
    void OpenMixer(){
        if(mixerOpen){mixerFlyout?.Hide();return;}
        mixerCards=new StackPanel{Orientation=Orientation.Horizontal,Spacing=12};
        var scroll=new ScrollViewer{HorizontalScrollBarVisibility=ScrollBarVisibility.Auto,HorizontalScrollMode=ScrollMode.Enabled,VerticalScrollMode=ScrollMode.Enabled,VerticalScrollBarVisibility=ScrollBarVisibility.Auto,Content=mixerCards,MaxWidth=565,MaxHeight=420};
        var panel=new StackPanel{Spacing=12};panel.Children.Add(new TextBlock{Text="Mezclador",FontSize=17,FontWeight=Microsoft.UI.Text.FontWeights.SemiBold});panel.Children.Add(scroll);
        mixerOpen=true;RefreshMixer();
        mixerFlyout=FlyoutFor(panel);mixerFlyout.Closed+=(_,_)=>{mixerOpen=false;cards.Clear();mixerCards=null;};mixerFlyout.ShowAt(mixerButton);
    }
    void RefreshMixer(){
        if(mixerCards==null)return;
        // Preserve focused editors and slider gestures when another phone joins/leaves.
        var current=snapshot.Sources.ToDictionary(m=>m.Id);
        foreach(var id in cards.Keys.ToArray()){
            if(!current.TryGetValue(id,out var m)||cards[id].Key!=m.Key){
                mixerCards.Children.Remove(cards[id].Root);cards.Remove(id);
            }
        }
        foreach(var m in snapshot.Sources){
            if(!cards.ContainsKey(m.Id)){
                var c=new Card(m,engine,ScheduleProfileSave);cards.Add(m.Id,c);
                if(m.Id==0)mixerCards.Children.Insert(0,c.Root);else mixerCards.Children.Add(c.Root);
            }
        }
        foreach(var m in snapshot.Sources)if(cards.TryGetValue(m.Id,out var card))card.Update(m);
    }
    void ScheduleProfileSave(){
        profileDirty=true;profileTimer.Stop();profileTimer.Start();
    }
    sealed class Card{
        public Border Root{get;}
        public string Key=>mic.Key;
        readonly TextBlock state,sensitivityLabel,volumeLabel,title,device,feedback;
        readonly ProgressBar meter;readonly Slider sensitivity,volume;readonly Engine engine;Mic mic;
        bool updating;
        public Card(Mic m,Engine e,Action scheduleSave){
            mic=m;engine=e;var stack=new StackPanel{Width=205,Spacing=5};
            title=new TextBlock{Text=m.Name,FontSize=15,FontWeight=Microsoft.UI.Text.FontWeights.SemiBold,TextTrimming=TextTrimming.CharacterEllipsis};
            stack.Children.Add(title);
            device=Text(m.Device,11);device.Opacity=.7;stack.Children.Add(device);
            state=Text("",11);stack.Children.Add(state);
            var rename=new TextBox{PlaceholderText="Nombre personalizado",MaxLength=40,Text=m.Name};
            rename.IsEnabled=!string.IsNullOrEmpty(m.Key);
            var save=new Button{Content="Guardar nombre",IsEnabled=rename.IsEnabled};
            stack.Children.Add(rename);stack.Children.Add(save);
            volumeLabel=Text("",12);volume=new Slider{Minimum=0,Maximum=1,StepFrequency=.01,Value=m.Volume,IsThumbToolTipEnabled=false};
            stack.Children.Add(volumeLabel);stack.Children.Add(volume);
            AutomationProperties.SetName(volume,m.Name+" volumen");
            sensitivityLabel=Text("",12);sensitivity=new Slider{Minimum=0,Maximum=1,StepFrequency=.01,Value=m.Gain,IsThumbToolTipEnabled=false};
            stack.Children.Add(sensitivityLabel);stack.Children.Add(sensitivity);
            meter=new ProgressBar{Minimum=0,Maximum=1,Height=4};stack.Children.Add(meter);
            feedback=Text("",11);feedback.Visibility=Visibility.Collapsed;stack.Children.Add(feedback);
            AutomationProperties.SetName(rename,"Nombre del dispositivo");
            AutomationProperties.SetName(sensitivity,m.Name+" sensibilidad");
            AutomationProperties.SetName(meter,"Nivel de entrada");
            save.Click+=(_,_)=>{var r=engine.Rename(mic.Id,rename.Text);feedback.Text=r.Ok?"Nombre guardado.":r.Error??"No se pudo guardar";feedback.Visibility=Visibility.Visible;};
            volume.ValueChanged+=(_,_)=>{if(updating)return;mic.Volume=(float)volume.Value;var r=engine.Volume(mic);if(!r.Ok){feedback.Text=r.Error??"No se pudo aplicar";feedback.Visibility=Visibility.Visible;}else scheduleSave();Labels();};
            sensitivity.ValueChanged+=(_,_)=>{if(updating)return;mic.Gain=(float)sensitivity.Value;var r=engine.Set(mic);if(!r.Ok){feedback.Text=r.Error??"No se pudo aplicar";feedback.Visibility=Visibility.Visible;}else scheduleSave();Labels();};
            if(m.Id!=0&&m.Key.StartsWith("android-key:",StringComparison.Ordinal)){
                var block=new Button{Content="Bloquear hasta reiniciar Wi-Fi"};
                ToolTipService.SetToolTip(block,"Desconecta esta identidad firmada durante la sesión actual. Reiniciar Wi-Fi elimina el bloqueo.");
                block.Click+=(_,_)=>{var r=engine.Revoke(mic.Id);feedback.Text=r.Ok?"Identidad bloqueada en esta sesión.":r.Error??"No se pudo bloquear";feedback.Visibility=Visibility.Visible;};
                stack.Children.Add(block);
            }
            Labels();Update(m);
            Root=new Border{Padding=new Thickness(12),CornerRadius=new CornerRadius(8),BorderThickness=new Thickness(1),Child=stack};
            if(Application.Current.Resources.TryGetValue("CardBackgroundFillColorDefaultBrush",out var bg)&&bg is Brush brush)Root.Background=brush;
            if(Application.Current.Resources.TryGetValue("CardStrokeColorDefaultBrush",out var br)&&br is Brush border)Root.BorderBrush=border;
        }
        void Labels(){volumeLabel.Text=$"Volumen  {volume.Value:P0}";sensitivityLabel.Text=$"Sensibilidad  {sensitivity.Value:P0}";}
        static double Level(float x)=>x<=.001?0:Math.Clamp((20*Math.Log10(x)+60)/60,0,1);
        public void Update(Mic m){mic=m;title.Text=m.Name;device.Text=m.Device+(m.Key.StartsWith("android-key:",StringComparison.Ordinal)?" · Identidad verificada":m.Id!=0?" · Identidad sin firma":"");state.Text=m.Active?"Activo":"Inactivo";meter.Value=Level(m.Raw);updating=true;sensitivity.Value=m.Gain;volume.Value=m.Volume;updating=false;Labels();}
    }
}
