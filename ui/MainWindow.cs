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
    IntPtr restoreStyle;
    bool fullscreen;
    readonly TextBlock metrics=new(){FontSize=11,HorizontalAlignment=HorizontalAlignment.Center,Visibility=Visibility.Collapsed};
    readonly UISettings system=new();
    readonly DispatcherTimer timer=new(){Interval=TimeSpan.FromMilliseconds(40)};
    readonly IntPtr hwnd;
    Snapshot snapshot=new();
    bool showMetrics,fast,closed,settingsOpen,mixerOpen;
    int startupFrames;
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
    public MainWindow(){
        Title="Karaoke";
        var shell=new Grid();shell.RowDefinitions.Add(new RowDefinition{Height=GridLength.Auto});shell.RowDefinitions.Add(new RowDefinition{Height=new GridLength(1,GridUnitType.Star)});
        shell.Children.Add(titleBar);Grid.SetRow(root,1);shell.Children.Add(root);Content=shell;
        ExtendsContentIntoTitleBar=true;SetTitleBar(titleBar);
        hwnd=WindowNative.GetWindowHandle(this);
        var app=AppWindow;
        if(app.Presenter is OverlappedPresenter p){p.IsAlwaysOnTop=true;p.IsResizable=true;p.IsMaximizable=true;p.IsMinimizable=true;}
        app.IsShownInSwitchers=false;
        SystemBackdrop=new MicaBackdrop{Kind=Microsoft.UI.Composition.SystemBackdrops.MicaKind.Base};
        EnsureFloating();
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
        root.Loaded+=(_,_)=>{EnsureFloating();CompactSize();ApplyAccent();Refresh();timer.Start();};
        timer.Tick+=(_,_)=>{
            if(!fullscreen&&AppWindow.Presenter.Kind==AppWindowPresenterKind.Overlapped){
                bool changed=EnsureFloating();
                if(startupFrames<30&&(changed||startupFrames==2))CompactSize();
            }
            startupFrames++;Refresh();
        };
        Closed+=(_,_)=>{closed=true;timer.Stop();system.ColorValuesChanged-=ColorChanged;engine.Dispose();};
    }
    bool EnsureFloating(){
        long old=GetWindowLongPtr(hwnd,-20).ToInt64();
        if((old&0x88)==0x88&&(old&0x40000)==0)return false;
        SetWindowLongPtr(hwnd,-20,new IntPtr((old|0x80)&~0x40000L));
        SetWindowPos(hwnd,new IntPtr(-1),0,0,0,0,0x0001|0x0002|0x0010|0x0020);
        return true;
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
        AutomationProperties.SetName(b,name);ToolTipService.SetToolTip(b,name);
        return b;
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
    }
    void StyleButtons(){
        // Native WinUI button styles retain system theme hover/pressed/focus resources.
        if(snapshot.Pc&&Application.Current.Resources.TryGetValue("AccentButtonStyle",out var value)&&value is Style st)micButton.Style=st;
        else micButton.ClearValue(FrameworkElement.StyleProperty);
        micButton.Width=64;micButton.Height=64;micButton.CornerRadius=new CornerRadius(32);micButton.Padding=new Thickness(0);
        AutomationProperties.SetName(micButton,snapshot.Pc?"Apagar micrófono de PC":"Activar micrófono de PC");
        ToolTipService.SetToolTip(micButton,snapshot.Pc?"Apagar micrófono":"Activar micrófono");
        qrButton.Opacity=snapshot.Lan?1:.82;
    }
    void Refresh(){
        if(closed)return;
        var old=snapshot.Pc;
        snapshot=engine.Snapshot();wave.Feed(snapshot.Wave,snapshot.Pc||snapshot.Lan);
        if(old!=snapshot.Pc)StyleButtons();
        if(snapshot.Error){engine.PC(false);engine.LAN(false);snapshot=engine.Snapshot();StyleButtons();_ = Error("El dispositivo de audio dejó de responder.");}
        if(showMetrics){
            var m=snapshot.Metrics;
            metrics.Text=snapshot.Lan?$"LAN {m.GetValueOrDefault("jitter")} ms  ·  Salida {m.GetValueOrDefault("output")} ms  ·  Pérdidas {m.GetValueOrDefault("missing")}":snapshot.Pc?"Micrófono de PC · WASAPI":"Sin entradas activas";
        }
        if(mixerOpen&&mixerCards!=null)RefreshMixer();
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
        var latency=new ToggleSwitch{Header="Baja latencia Wi-Fi",IsOn=fast,OnContent="",OffContent=""};
        latency.Toggled+=(_,_)=>{fast=latency.IsOn;engine.Fast(fast);};panel.Children.Add(latency);
        settingsFlyout=FlyoutFor(panel);settingsOpen=true;settingsFlyout.Closed+=(_,_)=>settingsOpen=false;settingsFlyout.ShowAt(settingsButton);
    }
    void ToggleFullscreen(){
        settingsFlyout?.Hide();mixerFlyout?.Hide();
        // Keep the floating HWND and its native WinUI content. A borderless
        // monitor-sized window avoids a conflicting presenter transition.
        if(fullscreen){
            SetWindowLongPtr(hwnd,-16,restoreStyle);
            titleBar.Visibility=Visibility.Visible;
            ExtendsContentIntoTitleBar=true;SetTitleBar(titleBar);
            SetWindowPos(hwnd,new IntPtr(-1),restoreBounds.X,restoreBounds.Y,restoreBounds.Width,restoreBounds.Height,0x0020);
            fullscreen=false;EnsureFloating();ApplyAccent();
        }else{
            var pos=AppWindow.Position;var size=AppWindow.Size;
            restoreBounds=new RectInt32(pos.X,pos.Y,size.Width,size.Height);
            restoreStyle=GetWindowLongPtr(hwnd,-16);
            var bounds=DisplayArea.GetFromWindowId(AppWindow.Id,DisplayAreaFallback.Primary).OuterBounds;
            fullscreen=true;
            titleBar.Visibility=Visibility.Collapsed;
            ExtendsContentIntoTitleBar=false;
            // WS_CAPTION | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_SYSMENU.
            long style=restoreStyle.ToInt64()&~0x00CF0000L;
            SetWindowLongPtr(hwnd,-16,new IntPtr(style));
            SetWindowPos(hwnd,new IntPtr(-1),bounds.X,bounds.Y,bounds.Width,bounds.Height,0x0020);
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
        dialog=new ContentDialog{Title="Conectar micrófono",XamlRoot=root.XamlRoot,Content=stack,PrimaryButtonText="Copiar enlace",SecondaryButtonText="Detener Wi-Fi",CloseButtonText="Cerrar"};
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
        public Border Root{get;} readonly TextBlock state,volumeLabel,noiseLabel;
        readonly ProgressBar raw,filtered;readonly Slider volume,noise;readonly Engine engine;Mic mic;
        public Card(Mic m,Engine e){
            mic=m;engine=e;var stack=new StackPanel{Width=175,Spacing=5};
            var title=new TextBlock{Text=m.Name,FontSize=15,FontWeight=Microsoft.UI.Text.FontWeights.SemiBold};
            stack.Children.Add(title);state=Text("",11);stack.Children.Add(state);
            volumeLabel=Text("",12);noiseLabel=Text("",12);
            volume=MakeSlider(m.Gain);noise=MakeSlider(m.Threshold);noise.StepFrequency=1.0/60;
            stack.Children.Add(volumeLabel);stack.Children.Add(volume);
            stack.Children.Add(noiseLabel);
            raw=new ProgressBar{Minimum=0,Maximum=1,Height=4};filtered=new ProgressBar{Minimum=0,Maximum=1,Height=4};
            if(Application.Current.Resources.TryGetValue("TextFillColorSecondaryBrush",out var muted)&&muted is Brush mutedBrush)raw.Foreground=mutedBrush;
            stack.Children.Add(raw);stack.Children.Add(filtered);stack.Children.Add(noise);
            AutomationProperties.SetName(volume,m.Name+" volumen");AutomationProperties.SetName(noise,m.Name+" cancelación");
            AutomationProperties.SetName(raw,"Nivel de entrada");AutomationProperties.SetName(filtered,"Nivel filtrado");
            ToolTipService.SetToolTip(noise,"Ajusta conjuntamente RNNoise y el umbral RMS. A la izquierda: desactivado. Gris: entrada; acento: salida filtrada.");
            volume.ValueChanged+=(_,_)=>Set();noise.ValueChanged+=(_,_)=>Set();Labels();Update(m);
            Root=new Border{Padding=new Thickness(12),CornerRadius=new CornerRadius(8),BorderThickness=new Thickness(1),Child=stack};
            if(Application.Current.Resources.TryGetValue("CardBackgroundFillColorDefaultBrush",out var bg)&&bg is Brush brush)Root.Background=brush;
            if(Application.Current.Resources.TryGetValue("CardStrokeColorDefaultBrush",out var br)&&br is Brush border)Root.BorderBrush=border;
        }
        static Slider MakeSlider(double value)=>new(){Minimum=0,Maximum=1,StepFrequency=.01,Value=value,IsThumbToolTipEnabled=false};
        void Set(){mic.Gain=(float)volume.Value;mic.Threshold=(float)noise.Value;engine.Set(mic);Labels();}
        void Labels(){volumeLabel.Text=$"Volumen  {volume.Value:P0}";noiseLabel.Text=noise.Value<=0?"Cancelación  Desactivada":$"Cancelación  {noise.Value*60-60:0} dBFS";}
        static double Level(float x)=>x<=.001?0:Math.Clamp((20*Math.Log10(x)+60)/60,0,1);
        public void Update(Mic m){state.Text=m.Active?"Activo":"Inactivo";raw.Value=Level(m.Raw);filtered.Value=Level(m.Filtered);}
    }
}
