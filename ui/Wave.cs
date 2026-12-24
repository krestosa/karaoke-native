using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Hosting;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Shapes;
using Microsoft.UI.Composition;
using Microsoft.UI;
using Windows.UI;
using Windows.Foundation;
using System.Diagnostics;
namespace Karaoke;

// A single connected stroke with a persistent, bounded sample history.
// Window moves never clear it. Resizing only changes the projection.
internal sealed class Wave : Canvas
{
    const double Period=.020, Edge=12;
    const int Capacity=512;
    readonly float[] history=new float[Capacity];
    readonly Queue<float> incoming=new();
    readonly Stopwatch clock=Stopwatch.StartNew();
    readonly Polyline trace=new(){StrokeThickness=1.5,StrokeLineJoin=PenLineJoin.Round,StrokeStartLineCap=PenLineCap.Round,StrokeEndLineCap=PenLineCap.Round,IsHitTestVisible=false};
    readonly SolidColorBrush brush=new(Colors.Gray);
    long step;int head;
    float envelope,last;
    bool active;
    Color accent=Colors.White,neutral=Colors.Gray;
    public Wave(){
        IsHitTestVisible=false;
        trace.Stroke=brush;Children.Add(trace);
        Loaded+=(_,_)=>Draw();
        SizeChanged+=(_,_)=>Draw();
    }
    public void SetAccent(Color c,Color n){accent=c;neutral=n;UpdateColor();}
    void UpdateColor(){
        var c=active?accent:neutral;
        brush.Color=Color.FromArgb((byte)(active?225:92),c.R,c.G,c.B);
    }
    public void Feed(float[] values,bool running){
        if(active!=running){active=running;UpdateColor();}
        if(!running)incoming.Clear();
        else foreach(float v in values){if(incoming.Count>=Capacity)incoming.Dequeue();incoming.Enqueue(Math.Clamp(v,0,1));}
        long next=(long)(clock.Elapsed.TotalSeconds/Period);
        if(next<=step)return;
        if(next-step>Capacity)step=next-Capacity;
        while(step<next){
            float value=active?(incoming.Count>0?incoming.Dequeue():last*.88f):0;
            last=value;float amp=value<=.001f?0:Math.Clamp((20*MathF.Log10(value)+60)/60,0,1);
            envelope+=(amp-envelope)*(amp>envelope?.65f:.38f);
            head=(head+1)%Capacity;history[head]=envelope;step++;
        }
        Draw();
    }
    void Draw(){
        double w=ActualWidth,h=ActualHeight;
        if(w<=2*Edge||h<2)return;
        double pitch=Math.Max(4.5,(w-2*Edge)/(Capacity-4)),mid=h/2;
        int count=Math.Min(Capacity-2,(int)Math.Ceiling((w-2*Edge)/pitch)+2);
        double amplitude=Math.Min(52,Math.Max(0,h/2-12));
        // Extra points outside both clip edges prevent gaps when the compositor
        // translates the entire stroke. A stalled UI retains a complete trace.
        var points=new PointCollection();
        for(int i=count-1;i>=-1;i--){
            int index=(head-Math.Max(0,i)+Capacity)%Capacity;
            double value=Math.Pow(history[index],1.65)*amplitude;
            double sign=((step-Math.Max(0,i))&1)==0?1:-1;
            points.Add(new Point(w-Edge-i*pitch,mid+sign*value));
        }
        trace.Points=points;
        Clip=new RectangleGeometry{Rect=new Rect(Edge,0,w-2*Edge,h)};
        ElementCompositionPreview.SetIsTranslationEnabled(trace,true);
        var visual=ElementCompositionPreview.GetElementVisual(trace);
        var animation=visual.Compositor.CreateScalarKeyFrameAnimation();
        animation.Duration=TimeSpan.FromSeconds(Period);
        var linear=visual.Compositor.CreateLinearEasingFunction();
        animation.InsertKeyFrame(0,0,linear);
        animation.InsertKeyFrame(1,(float)-pitch,linear);
        visual.StartAnimation("Translation.X",animation);
    }
}
