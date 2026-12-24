using Microsoft.UI.Xaml;
namespace Karaoke;
public partial class App : Application
{
    private MainWindow? window;
    private System.Threading.Mutex? instance;
    public App(){ InitializeComponent(); }
    protected override void OnLaunched(LaunchActivatedEventArgs args){
        var sid=System.Security.Principal.WindowsIdentity.GetCurrent().User?.Value??Environment.UserName;
        instance=new System.Threading.Mutex(false,@"Local\Karaoke.Native."+sid,out bool first);
        if(!first){instance.Dispose();instance=null;Exit();return;}
        window=new MainWindow();window.Closed+=(_,_)=>{instance?.Dispose();instance=null;};window.Activate();
    }
}
