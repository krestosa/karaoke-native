using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media.Imaging;
using Windows.Media.Control;
using Windows.Graphics.Imaging;
using Windows.Storage.Streams;
using System.Text.Json;
using Windows.ApplicationModel;
namespace Karaoke;

internal sealed class NowPlaying : IDisposable
{
    readonly DispatcherQueue queue;
    readonly Action<Track> changed;
    GlobalSystemMediaTransportControlsSessionManager? manager;
    GlobalSystemMediaTransportControlsSession? session;
    bool disposed,refreshing,dirty;
    readonly List<GlobalSystemMediaTransportControlsSession> watched=new();
    static readonly Dictionary<string,string> names=new(StringComparer.OrdinalIgnoreCase);
    internal sealed record Track(string Title="",string Artist="",string Album="",string App="",string Source="",string Status="",byte[]? Art=null)
    {
        public byte[] Json()=>JsonSerializer.SerializeToUtf8Bytes(new{title=Title,artist=Artist,album=Album,app=App,status=Status,art=Art==null?"":Convert.ToBase64String(Art)});
    }
    public NowPlaying(DispatcherQueue queue,Action<Track> changed){this.queue=queue;this.changed=changed;}
    public async Task Start(){
        try{
            var m=await GlobalSystemMediaTransportControlsSessionManager.RequestAsync();
            if(disposed)return;
            manager=m;
            m.CurrentSessionChanged+=Current;
            m.SessionsChanged+=Sessions;
            Refresh();
        }catch(Exception ex){System.Diagnostics.Debug.WriteLine(ex);}
    }
    void Current(GlobalSystemMediaTransportControlsSessionManager s,CurrentSessionChangedEventArgs e)=>Schedule();
    void Sessions(GlobalSystemMediaTransportControlsSessionManager s,SessionsChangedEventArgs e)=>Schedule();
    void Properties(GlobalSystemMediaTransportControlsSession s,MediaPropertiesChangedEventArgs e)=>Schedule();
    void Playback(GlobalSystemMediaTransportControlsSession s,PlaybackInfoChangedEventArgs e)=>Schedule();
    void Schedule(){queue.TryEnqueue(Refresh);}
    void Select(GlobalSystemMediaTransportControlsSession? value){
        if(session==value)return;
        if(session!=null)session.MediaPropertiesChanged-=Properties;
        session=value;
        if(session!=null)session.MediaPropertiesChanged+=Properties;
    }
    void Watch(IReadOnlyList<GlobalSystemMediaTransportControlsSession> sessions){
        foreach(var old in watched.Where(s=>!sessions.Contains(s)).ToArray()){old.PlaybackInfoChanged-=Playback;watched.Remove(old);}
        foreach(var next in sessions.Where(s=>!watched.Contains(s))){next.PlaybackInfoChanged+=Playback;watched.Add(next);}
    }
    static string Name(string id){
        if(names.TryGetValue(id,out var cached))return cached;
        var name=ResolveName(id);
        if(names.Count>=128)names.Clear();
        names[id]=name;return name;
    }
    static string ResolveName(string id){
        try{var name=AppInfo.GetFromAppUserModelId(id).DisplayInfo.DisplayName;if(!string.IsNullOrEmpty(name))return name;}catch{}
        var lower=id.ToLowerInvariant();
        foreach(var (token,name) in new[]{("spotify","Spotify"),("chrome","Google Chrome"),("msedge","Microsoft Edge"),("brave","Brave"),("firefox","Firefox"),("vlc","VLC"),("foobar","foobar2000"),("music.ui","Media Player")})
            if(lower.Contains(token))return name;
        try{
            var type=Type.GetTypeFromProgID("Shell.Application");
            if(type!=null){
                dynamic? shell=Activator.CreateInstance(type);
                dynamic? folder=shell?.NameSpace("shell:AppsFolder");
                if(folder!=null)foreach(dynamic item in folder.Items()){
                    string path=Convert.ToString(item.Path)??"";
                    if(string.Equals(path,id,StringComparison.OrdinalIgnoreCase)){
                        string display=Convert.ToString(item.Name)??"";
                        if(!string.IsNullOrWhiteSpace(display))return display;
                    }
                }
            }
        }catch{}
        var fallback=System.IO.Path.GetFileNameWithoutExtension(id.Split('!')[0]);
        return string.IsNullOrWhiteSpace(fallback)||fallback.All(Uri.IsHexDigit)?"Aplicación multimedia":fallback;
    }
    static string Clip(string? s)=>string.IsNullOrEmpty(s)?"":s.Length>512?s[..512]:s;
    static async Task<byte[]?> Art(IRandomAccessStreamReference? reference){
        if(reference==null)return null;
        try{
            using var stream=await reference.OpenReadAsync();
            if(stream.Size==0||stream.Size>8*1024*1024)return null;
            var decoder=await BitmapDecoder.CreateAsync(stream);
            if(decoder.PixelWidth==0||decoder.PixelHeight==0||decoder.PixelWidth>4096||decoder.PixelHeight>4096)return null;
            using var bitmap=await decoder.GetSoftwareBitmapAsync(BitmapPixelFormat.Bgra8,BitmapAlphaMode.Ignore);
            using var result=new InMemoryRandomAccessStream();
            var encoder=await BitmapEncoder.CreateAsync(BitmapEncoder.JpegEncoderId,result);
            encoder.SetSoftwareBitmap(bitmap);
            double scale=Math.Min(1,256.0/Math.Max(decoder.PixelWidth,decoder.PixelHeight));
            encoder.BitmapTransform.ScaledWidth=(uint)Math.Max(1,Math.Round(decoder.PixelWidth*scale));
            encoder.BitmapTransform.ScaledHeight=(uint)Math.Max(1,Math.Round(decoder.PixelHeight*scale));
            await encoder.FlushAsync();
            if(result.Size==0||result.Size>80000)return null;
            result.Seek(0);using var reader=new DataReader(result.GetInputStreamAt(0));
            await reader.LoadAsync((uint)result.Size);var bytes=new byte[(int)result.Size];reader.ReadBytes(bytes);return bytes;
        }catch{return null;}
    }
    async void Refresh(){
        if(disposed||manager==null)return;
        if(refreshing){dirty=true;return;}
        refreshing=true;
        try{
            do{
                dirty=false;
                var sessions=manager.GetSessions();
                Watch(sessions);
                var selected=manager.GetCurrentSession();
                if(selected?.GetPlaybackInfo()?.PlaybackStatus!=GlobalSystemMediaTransportControlsSessionPlaybackStatus.Playing)
                    selected=sessions.FirstOrDefault(s=>s.GetPlaybackInfo()?.PlaybackStatus==GlobalSystemMediaTransportControlsSessionPlaybackStatus.Playing)??selected;
                Select(selected);
                if(selected==null){changed(new());continue;}
                var props=await selected.TryGetMediaPropertiesAsync();
                var status=selected.GetPlaybackInfo()?.PlaybackStatus.ToString()??"";
                if(props==null||status=="Closed"||status=="Stopped"){if(!disposed&&!dirty)changed(new());continue;}
                var art=await Art(props.Thumbnail);
                if(!disposed&&!dirty)changed(new(Clip(props.Title),Clip(props.Artist),Clip(props.AlbumTitle),Clip(Name(selected.SourceAppUserModelId)),Clip(selected.SourceAppUserModelId),status,art));
            }while(dirty&&!disposed);
        }catch(Exception ex){System.Diagnostics.Debug.WriteLine(ex);if(!disposed)changed(new());}
        finally{refreshing=false;}
    }
    public void Dispose(){
        disposed=true;Select(null);Watch(Array.Empty<GlobalSystemMediaTransportControlsSession>());
        if(manager!=null){manager.CurrentSessionChanged-=Current;manager.SessionsChanged-=Sessions;manager=null;}
    }
}

internal sealed class PlayingCard : Grid
{
    readonly TextBlock app=new(){FontSize=11,Opacity=.7,TextTrimming=TextTrimming.CharacterEllipsis};
    readonly TextBlock title=new(){FontSize=15,FontWeight=Microsoft.UI.Text.FontWeights.SemiBold,TextTrimming=TextTrimming.CharacterEllipsis};
    readonly TextBlock artist=new(){FontSize=12,TextTrimming=TextTrimming.CharacterEllipsis};
    readonly TextBlock album=new(){FontSize=11,Opacity=.7,TextTrimming=TextTrimming.CharacterEllipsis};
    readonly Image cover=new(){Width=60,Height=60,Stretch=Microsoft.UI.Xaml.Media.Stretch.UniformToFill};
    readonly Border artBox;
    int revision;
    public PlayingCard(){
        ColumnSpacing=12;VerticalAlignment=VerticalAlignment.Top;
        ColumnDefinitions.Add(new(){Width=new GridLength(1,GridUnitType.Star)});
        ColumnDefinitions.Add(new(){Width=GridLength.Auto});
        var text=new StackPanel{Spacing=2};text.Children.Add(app);text.Children.Add(title);text.Children.Add(artist);text.Children.Add(album);Children.Add(text);
        artBox=new Border{CornerRadius=new CornerRadius(6),Child=cover,VerticalAlignment=VerticalAlignment.Center};
        SetColumn(artBox,1);Children.Add(artBox);Visibility=Visibility.Collapsed;Margin=new Thickness(0,4,0,8);
    }
    public async void Update(NowPlaying.Track track){
        int id=++revision;
        Visibility=string.IsNullOrEmpty(track.Title)?Visibility.Collapsed:Visibility.Visible;
        app.Text=track.App+(track.Status=="Paused"?" · En pausa":"");
        title.Text=track.Title;artist.Text=track.Artist;album.Text=track.Album;
        artist.Visibility=string.IsNullOrEmpty(track.Artist)?Visibility.Collapsed:Visibility.Visible;
        album.Visibility=string.IsNullOrEmpty(track.Album)?Visibility.Collapsed:Visibility.Visible;
        artBox.Visibility=Visibility.Collapsed;cover.Source=null;
        if(track.Art==null)return;
        try{
            using var data=new InMemoryRandomAccessStream();
            using(var writer=new DataWriter(data)){writer.WriteBytes(track.Art);await writer.StoreAsync();writer.DetachStream();}
            data.Seek(0);
            var image=new BitmapImage();await image.SetSourceAsync(data);
            if(id==revision){cover.Source=image;artBox.Visibility=Visibility.Visible;}
        }catch{}
    }
}
