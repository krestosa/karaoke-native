using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Shapes;
using Microsoft.UI;
using Windows.UI;
using System.Diagnostics;
namespace Karaoke;

// Fixed timeline; the render clock never re-anchors to network packet arrivals.
internal sealed class Wave : Canvas
{
    const int Capacity=512;
    const double Period=.020, Pitch=4.5, EdgeInset=12;
    readonly Rectangle[] bars = new Rectangle[Capacity];
    readonly float[] history = new float[Capacity];
    readonly Queue<float> incoming = new();
    readonly Stopwatch clock=Stopwatch.StartNew();
    readonly SolidColorBrush accent=new(Colors.White), idle=new(Colors.Gray);
    long step;int head,previousVisible;float envelope,last;bool active;
    public Wave(){
        IsHitTestVisible=false;
        for(int i=0;i<Capacity;i++){
            bars[i]=new Rectangle{Width=2.2,Height=2,RadiusX=1.1,RadiusY=1.1,Fill=idle,RenderTransform=new TranslateTransform(),Visibility=Visibility.Collapsed};
            Children.Add(bars[i]);
        }
        Loaded+=(_,_)=>CompositionTarget.Rendering+=Render;
        Unloaded+=(_,_)=>CompositionTarget.Rendering-=Render;
    }
    public void SetAccent(Color c,Color neutral){accent.Color=c;idle.Color=neutral;}
    public void Feed(float[] values,bool running){
        active=running;
        if(!running){incoming.Clear();return;}
        foreach(float value in values){
            if(incoming.Count>=6)incoming.Dequeue();
            incoming.Enqueue(Math.Clamp(value,0,1));
        }
    }
    void Render(object? sender,object e){
        double t=clock.Elapsed.TotalSeconds/Period;
        long next=(long)Math.Floor(t);
        if(next-step>Capacity)step=next-Capacity;
        while(step<next){
            float input=active?(incoming.Count>0?incoming.Dequeue():last*.86f):0;
            last=input;float normalized=input<=.00001f?0:Math.Clamp((20*MathF.Log10(input)+60)/60,0,1);
            envelope+=(normalized-envelope)*(normalized>envelope?.65f:.35f);
            head=(head+1)%Capacity;history[head]=envelope;step++;
        }
        double h=ActualHeight,w=ActualWidth;
        if(w<=0||h<=0)return;
        int visible=Math.Min(Capacity,(int)Math.Ceiling(Math.Max(0,w-EdgeInset*2)/Pitch)+1);
        double right=w-EdgeInset,frac=t-next;
        for(int i=0;i<Math.Max(visible,previousVisible);i++){
            var bar=bars[i];
            double x=right-(i+frac)*Pitch;
            if(i>=visible||x<EdgeInset){if(bar.Visibility!=Visibility.Collapsed)bar.Visibility=Visibility.Collapsed;continue;}
            if(bar.Visibility!=Visibility.Visible)bar.Visibility=Visibility.Visible;
            double amp=history[(head-i+Capacity)%Capacity];
            double height=2+Math.Pow(amp,1.65)*Math.Min(105,Math.Max(0,h-18));
            bar.Height=height;
            bar.Fill=amp>.025?accent:idle;
            double fade=Math.Min(1,Math.Max(0,(x-EdgeInset)/14));
            bar.Opacity=fade*(amp>.025?.95:.30);
            var transform=(TranslateTransform)bar.RenderTransform;
            transform.X=x;transform.Y=(h-height)/2;
        }
        previousVisible=visible;
    }
}
