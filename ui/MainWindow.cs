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
    readonly Grid root=new();
    readonly TitleBar titleBar=new(){Title="Karaoke"};
    readonly Wave wave=new();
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
    bool fast=true,exclusiveOutput=true;
    Flyout? settingsFlyout,mixerFlyout;
    ContentDialog? dialog;
    StackPanel? mixerCards;
    string sourceSignature="";
    readonly Dictionary<ulong,Card> cards=new();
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
        var shell=new Grid();shell.RowDefinitions.Add(new RowDefinition{Height=GridLength.Auto});shell.RowDefinitions.Add(new RowDefinition{Height=new GridLength(1,GridUnitType.Star)});
        shell.Children.Add(titleBar);Grid.SetRow(root,1);shell.Children.Add(root);Content=shell;
        ExtendsContentIntoTitleBar=true;SetTitleBar(titleBar);
        hwnd=WindowNative.GetWindowHandle(this);
        var app=AppWindow;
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
        root.Children.Add(wave);
        Grid.SetRow(metrics,1);root.Children.Add(metrics);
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
        Grid.SetColumn(right,2);controls.Children.Add(right);Grid.SetRow(controls,2);root.Children.Add(controls);
        settingsButton.Click+=(_,_)=>OpenSettings();
        mixerButton.Click+=(_,_)=>OpenMixer();
        qrButton.Click+=async(_,_)=>await OpenQr();
        fullscreenButton.Click+=(_,_)=>ToggleFullscreen();
        var f11=new KeyboardAccelerator{Key=Windows.System.VirtualKey.F11};
        f11.Invoked+=(_,args)=>{if(dialog==null){ToggleFullscreen();args.Handled=true;}};
        root.KeyboardAccelerators.Add(f11);
        micButton.Click+=async(_,_)=>{var r=engine.PC(!snapshot.Pc);if(!r.Ok)await Error(r.Error);Refresh();};
        system.ColorValuesChanged+=ColorChanged;root.ActualThemeChanged+=(_,_)=>ApplyAccent();
        root.Loaded+=(_,_)=>{
            ApplyAccent();Refresh();
            if(!SetWindowSubclass(hwnd,nativeProc,TimerId,0)||SetTimer(hwnd,TimerId,20,IntPtr.Zero)==0)throw new InvalidOperationException("No se pudo iniciar el reloj de audio.");
        };
        Closed+=(_,_)=>{closed=true;KillTimer(hwnd,TimerId);RemoveWindowSubclass(hwnd,nativeProc,TimerId);system.ColorValuesChanged-=ColorChanged;engine.Dispose();};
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
        if(snapshot.Error){engine.PC(false);engine.LAN(false);snapshot=engine.Snapshot();StyleButtons();_ = Error("El dispositivo de audio dejó de responder.");}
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
        dialog=new ContentDialog{XamlRoot=root.XamlRoot,Title="Karaoke",Content=message??"No se pudo realizar la acción.",CloseButtonText="Cerrar"};
        try{await dialog.ShowAsync();}finally{dialog=null;}
    }
    static TextBlock Text(string value,double size=13)=>new(){Text=value,FontSize=size,TextWrapping=TextWrapping.Wrap};
    static Flyout FlyoutFor(FrameworkElement content)=>new(){Content=content,Placement=FlyoutPlacementMode.Top,ShouldConstrainToRootBounds=false};
    void OpenSettings(){
        if(settingsOpen){settingsFlyout?.Hide();return;}
        var d=engine.Devices();
        var panel=new StackPanel{Width=290,Spacing=10};
        panel.Children.Add(new TextBlock{Text="Configuración",FontSize=17,FontWeight=Microsoft.UI.Text.FontWeights.SemiBold});
        bool canChange=!snapshot.Pc&&!snapshot.Lan;
        var input=Picker("Micrófono",d.Inputs,d.Input,canChange);
        var output=Picker("Salida",d.Outputs,d.Output,canChange);
        panel.Children.Add(input);panel.Children.Add(output);
        input.SelectionChanged+=(_,_)=>{if(input.SelectedIndex>=0&&output.SelectedIndex>=0)engine.Select(input.SelectedIndex,output.SelectedIndex);};
        output.SelectionChanged+=(_,_)=>{if(input.SelectedIndex>=0&&output.SelectedIndex>=0)engine.Select(input.SelectedIndex,output.SelectedIndex);};
        if(!canChange)panel.Children.Add(Text("Detené las entradas para cambiar dispositivos.",11));
        var metricSwitch=new ToggleSwitch{Header="Mostrar métricas",IsOn=showMetrics,OnContent="",OffContent=""};
        metricSwitch.Toggled+=(_,_)=>{showMetrics=metricSwitch.IsOn;metrics.Visibility=showMetrics?Visibility.Visible:Visibility.Collapsed;Refresh();};panel.Children.Add(metricSwitch);
        var exclusive=new ToggleSwitch{Header="Salida exclusiva",IsOn=exclusiveOutput,IsEnabled=canChange,OnContent="",OffContent=""};
        panel.Children.Add(exclusive);
        panel.Children.Add(Text("Modo de baja latencia: reserva la salida para Karaoke. Para música externa o USB y Wi-Fi simultáneos, desactivá esta opción.",11));
        var latency=new ToggleSwitch{Header="Baja latencia Wi-Fi",IsOn=fast||exclusiveOutput,IsEnabled=!exclusiveOutput,OnContent="",OffContent=""};
        exclusive.Toggled+=(_,_)=>{var r=engine.ExclusiveOutput(exclusive.IsOn);if(r.Ok){exclusiveOutput=exclusive.IsOn;latency.IsEnabled=!exclusiveOutput;latency.IsOn=fast||exclusiveOutput;}else{exclusive.IsOn=exclusiveOutput;}};
        latency.Toggled+=(_,_)=>{if(!exclusiveOutput){fast=latency.IsOn;engine.Fast(fast);}};panel.Children.Add(latency);
        var floatingSwitch=new ToggleSwitch{Header="Ventana flotante",IsOn=floating,OnContent="",OffContent=""};
        floatingSwitch.Toggled+=(_,_)=>{floating=floatingSwitch.IsOn;ApplyFloating();};panel.Children.Add(floatingSwitch);
        settingsFlyout=FlyoutFor(panel);settingsOpen=true;settingsFlyout.Closed+=(_,_)=>settingsOpen=false;settingsFlyout.ShowAt(settingsButton);
    }
    void ToggleFullscreen(){
        settingsFlyout?.Hide();mixerFlyout?.Hide();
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
        if(!snapshot.Lan){var r=engine.LAN(true);if(!r.Ok){await Error(r.Error);return;}Refresh();}
        var q=engine.Qr();if(q.Size<=0||q.Bits.Length!=q.Size*q.Size){await Error(q.Error);return;}
        double step=2,side=(q.Size+8)*step;
        var code=new Canvas{Width=side,Height=side,Background=new SolidColorBrush(Colors.White),HorizontalAlignment=HorizontalAlignment.Center};
        var black=new SolidColorBrush(Colors.Black);
        for(int y=0;y<q.Size;y++)for(int x=0;x<q.Size;x++)if(q.Bits[y*q.Size+x]=='1'){var pixel=new Rectangle{Width=step,Height=step,Fill=black};Canvas.SetLeft(pixel,(x+4)*step);Canvas.SetTop(pixel,(y+4)*step);code.Children.Add(pixel);}
        var stack=new StackPanel{Spacing=5,HorizontalAlignment=HorizontalAlignment.Center};
        stack.Children.Add(code);
        stack.Children.Add(new TextBlock{Text="Escaneá el QR desde Karaoke Mic en Android.",TextWrapping=TextWrapping.Wrap,FontSize=12,MaxWidth=230,TextAlignment=TextAlignment.Center});
        dialog=new ContentDialog{Title="Conectar app Android",XamlRoot=root.XamlRoot,Content=stack,PrimaryButtonText="Copiar enlace",SecondaryButtonText="Detener Wi-Fi",CloseButtonText="Cerrar"};
        dialog.PrimaryButtonClick+=(_,e)=>{var data=new DataPackage();data.SetText(q.Url);Clipboard.SetContent(data);e.Cancel=true;};
        dialog.SecondaryButtonClick+=(_,_)=>{engine.LAN(false);Refresh();};
        try{await dialog.ShowAsync();}finally{dialog=null;}
    }
    void OpenMixer(){
        if(mixerOpen){mixerFlyout?.Hide();return;}
        mixerCards=new StackPanel{Orientation=Orientation.Horizontal,Spacing=12};
        var scroll=new ScrollViewer{HorizontalScrollBarVisibility=ScrollBarVisibility.Auto,HorizontalScrollMode=ScrollMode.Enabled,VerticalScrollMode=ScrollMode.Disabled,VerticalScrollBarVisibility=ScrollBarVisibility.Disabled,Content=mixerCards,MaxWidth=565};
        var panel=new StackPanel{Spacing=12};panel.Children.Add(new TextBlock{Text="Mezclador",FontSize=17,FontWeight=Microsoft.UI.Text.FontWeights.SemiBold});panel.Children.Add(scroll);
        sourceSignature="";mixerOpen=true;RefreshMixer();
        mixerFlyout=FlyoutFor(panel);mixerFlyout.Closed+=(_,_)=>{mixerOpen=false;cards.Clear();mixerCards=null;};mixerFlyout.ShowAt(mixerButton);
    }
    void RefreshMixer(){
        if(mixerCards==null)return;
        var sig=string.Join(",",snapshot.Sources.Select(m=>m.Id));
        if(sig!=sourceSignature){
            sourceSignature=sig;cards.Clear();mixerCards.Children.Clear();
            foreach(var m in snapshot.Sources){var c=new Card(m,engine);cards.Add(m.Id,c);mixerCards.Children.Add(c.Root);}
        }
        foreach(var m in snapshot.Sources)if(cards.TryGetValue(m.Id,out var card))card.Update(m);
    }
    sealed class Card{
        public Border Root{get;} readonly TextBlock state,volumeLabel;
        readonly ProgressBar meter;readonly Slider volume;readonly Engine engine;Mic mic;
        public Card(Mic m,Engine e){
            mic=m;engine=e;var stack=new StackPanel{Width=175,Spacing=5};
            var title=new TextBlock{Text=m.Name,FontSize=15,FontWeight=Microsoft.UI.Text.FontWeights.SemiBold};
            stack.Children.Add(title);state=Text("",11);stack.Children.Add(state);
            volumeLabel=Text("",12);volume=MakeSlider(m.Gain);
            stack.Children.Add(volumeLabel);stack.Children.Add(volume);
            meter=new ProgressBar{Minimum=0,Maximum=1,Height=4};
            stack.Children.Add(meter);
            AutomationProperties.SetName(volume,m.Name+" volumen");
            AutomationProperties.SetName(meter,"Nivel de entrada");
            volume.ValueChanged+=(_,_)=>Set();Labels();Update(m);
            Root=new Border{Padding=new Thickness(12),CornerRadius=new CornerRadius(8),BorderThickness=new Thickness(1),Child=stack};
            if(Application.Current.Resources.TryGetValue("CardBackgroundFillColorDefaultBrush",out var bg)&&bg is Brush brush)Root.Background=brush;
            if(Application.Current.Resources.TryGetValue("CardStrokeColorDefaultBrush",out var br)&&br is Brush border)Root.BorderBrush=border;
        }
        static Slider MakeSlider(double value)=>new(){Minimum=0,Maximum=1,StepFrequency=.01,Value=value,IsThumbToolTipEnabled=false};
        void Set(){mic.Gain=(float)volume.Value;engine.Set(mic);Labels();}
        void Labels(){volumeLabel.Text=$"Volumen  {volume.Value:P0}";}
        static double Level(float x)=>x<=.001?0:Math.Clamp((20*Math.Log10(x)+60)/60,0,1);
        public void Update(Mic m){state.Text=m.Active?"Activo":"Inactivo";meter.Value=Level(m.Raw);}
    }
}
