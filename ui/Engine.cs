using System.Runtime.InteropServices;
using System.Text.Json;
namespace Karaoke;

internal sealed class Engine : IDisposable
{
    private IntPtr handle = karaoke_new();
    [DllImport("karaoke_engine.dll", CallingConvention=CallingConvention.Cdecl)] static extern IntPtr karaoke_new();
    [DllImport("karaoke_engine.dll", CallingConvention=CallingConvention.Cdecl)] static extern void karaoke_free(IntPtr p);
    [DllImport("karaoke_engine.dll", CallingConvention=CallingConvention.Cdecl)] static extern void karaoke_string_free(IntPtr p);
    [DllImport("karaoke_engine.dll", CallingConvention=CallingConvention.Cdecl)] static extern IntPtr karaoke_snapshot(IntPtr p);
    [DllImport("karaoke_engine.dll", CallingConvention=CallingConvention.Cdecl)] static extern IntPtr karaoke_pc(IntPtr p,int on);
    [DllImport("karaoke_engine.dll", CallingConvention=CallingConvention.Cdecl)] static extern IntPtr karaoke_lan(IntPtr p,int on);
    [DllImport("karaoke_engine.dll", CallingConvention=CallingConvention.Cdecl)] static extern IntPtr karaoke_controls(IntPtr p,ulong id,float gain);
    [DllImport("karaoke_engine.dll", CallingConvention=CallingConvention.Cdecl)] static extern void karaoke_fast(IntPtr p,int on);
    [DllImport("karaoke_engine.dll", CallingConvention=CallingConvention.Cdecl)] static extern IntPtr karaoke_devices(IntPtr p,int refresh);
    [DllImport("karaoke_engine.dll", CallingConvention=CallingConvention.Cdecl)] static extern IntPtr karaoke_select(IntPtr p,nuint i,nuint o);
    [DllImport("karaoke_engine.dll", CallingConvention=CallingConvention.Cdecl)] static extern IntPtr karaoke_qr(IntPtr p);
    static readonly JsonSerializerOptions Json = new(){PropertyNameCaseInsensitive=true};
    static T Read<T>(IntPtr p){try{return JsonSerializer.Deserialize<T>(Marshal.PtrToStringUTF8(p)!,Json)!;}finally{karaoke_string_free(p);}}
    [DllImport("karaoke_engine.dll", CallingConvention=CallingConvention.Cdecl)] static extern nuint karaoke_wave(IntPtr p,[Out] float[] output,nuint length);
    public int Wave(float[] output)=>(int)karaoke_wave(handle,output,(nuint)output.Length);
    public Snapshot Snapshot()=>Read<Snapshot>(karaoke_snapshot(handle));
    public Result PC(bool on)=>Read<Result>(karaoke_pc(handle,on?1:0));
    public Result LAN(bool on)=>Read<Result>(karaoke_lan(handle,on?1:0));
    [DllImport("karaoke_engine.dll", CallingConvention=CallingConvention.Cdecl)] static extern IntPtr karaoke_lan_recheck(IntPtr p);
    public Result RecheckLAN()=>Read<Result>(karaoke_lan_recheck(handle));
    [DllImport("karaoke_engine.dll", CallingConvention=CallingConvention.Cdecl)] static extern IntPtr karaoke_revoke(IntPtr p,ulong id);
    public Result Revoke(ulong id)=>Read<Result>(karaoke_revoke(handle,id));
    [DllImport("karaoke_engine.dll", CallingConvention=CallingConvention.Cdecl)] static extern IntPtr karaoke_controls_live(IntPtr p,ulong id,float gain);
    [DllImport("karaoke_engine.dll", CallingConvention=CallingConvention.Cdecl)] static extern IntPtr karaoke_profiles_flush();
    [DllImport("karaoke_engine.dll", CallingConvention=CallingConvention.Cdecl)] static extern IntPtr karaoke_volume(IntPtr p,ulong id,float volume);
    public Result Volume(Mic mic)=>Read<Result>(karaoke_volume(handle,mic.Id,mic.Volume));
    public Result Set(Mic mic)=>Read<Result>(karaoke_controls_live(handle,mic.Id,mic.Gain));
    public static Result FlushProfiles()=>Read<Result>(karaoke_profiles_flush());
    [DllImport("karaoke_engine.dll", CallingConvention=CallingConvention.Cdecl)] static extern IntPtr karaoke_rename(IntPtr p,ulong id,byte[] data,nuint len);
    public Result Rename(ulong id,string name){var data=System.Text.Encoding.UTF8.GetBytes(name);return Read<Result>(karaoke_rename(handle,id,data,(nuint)data.Length));}
    [DllImport("karaoke_engine.dll", CallingConvention=CallingConvention.Cdecl)] static extern IntPtr karaoke_exclusive_output(IntPtr p,int on);
    public Result ExclusiveOutput(bool on)=>Read<Result>(karaoke_exclusive_output(handle,on?1:0));
    public void Fast(bool on)=>karaoke_fast(handle,on?1:0);
    public Devices Devices(bool refresh=false)=>Read<Devices>(karaoke_devices(handle,refresh?1:0));
    public Result Select(int input,int output)=>Read<Result>(karaoke_select(handle,(nuint)input,(nuint)output));
    public Qr Qr()=>Read<Qr>(karaoke_qr(handle));
    [DllImport("karaoke_engine.dll", CallingConvention=CallingConvention.Cdecl)] static extern void karaoke_media(IntPtr p,byte[] data,nuint length);
    public void Media(byte[] data){if(handle!=IntPtr.Zero)karaoke_media(handle,data,(nuint)data.Length);}
    public void Dispose(){if(handle!=IntPtr.Zero){karaoke_free(handle);handle=IntPtr.Zero;}}
}
internal sealed class Result { public bool Ok{get;set;} public bool Changed{get;set;} public string? Error{get;set;} }
internal sealed class Mic
{
    public ulong Id{get;set;} public string Name{get;set;}=""; public bool Active{get;set;}
    public string Device{get;set;}=""; public string Key{get;set;}="";
    public float Gain{get;set;} public float Volume{get;set;}=1;
    public float Raw{get;set;} public float Filtered{get;set;}
}
internal sealed class Snapshot
{
    public Mic[] Sources{get;set;}=[];public bool Pc{get;set;}public bool Lan{get;set;}
    public Dictionary<string,ulong> Metrics{get;set;}=new();public bool Error{get;set;}
}
internal sealed class Devices { public string[] Inputs{get;set;}=[];public string[] Outputs{get;set;}=[];public int Input{get;set;}public int Output{get;set;} }
internal sealed class Qr {public int Size{get;set;}public string Bits{get;set;}="";public string Url{get;set;}="";public string? Error{get;set;}}
