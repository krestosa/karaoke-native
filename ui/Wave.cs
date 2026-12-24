using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Hosting;
using Microsoft.UI.Composition;
using Microsoft.UI;
using Windows.UI;
using System.Diagnostics;
using System.Numerics;
namespace Karaoke;

// A fixed lattice of recycled bars, all driven by one compositor clock.
// No animation is restarted when a sample arrives or a window is moved.
internal sealed class Wave : Canvas
{
    const double Period=.020, Edge=12;
    const int Capacity=512;
    const int Ahead=2, Behind=8;
    readonly float[] history=new float[Capacity];
    readonly Queue<float> incoming=new(Capacity);
    readonly Stopwatch clock=Stopwatch.StartNew();
    readonly List<SpriteVisual> bars=new();
    ContainerVisual? layer;
    Compositor? compositor;
    CompositionPropertySet? phase;
    CompositionColorBrush? accentBrush,idleBrush;
    Color accent=Colors.White,neutral=Colors.Gray;
    double width,height,pitch;
    long step,originStep;
    int head,count;
    float envelope,last;
    bool active;
    Windows.Foundation.IAsyncAction? pendingCommit;
    public Wave(){
        IsHitTestVisible=false;
        Loaded+=(_,_)=>Initialize();
        SizeChanged+=(_,_)=>Resize();
        Unloaded+=(_,_)=>{phase?.StopAnimation("Phase");ElementCompositionPreview.SetElementChildVisual(this,null);bars.Clear();layer=null;phase=null;compositor=null;width=height=0;};
    }
    void Initialize(){
        if(layer!=null)return;
        compositor=ElementCompositionPreview.GetElementVisual(this).Compositor;
        layer=compositor.CreateContainerVisual();
        accentBrush=compositor.CreateColorBrush(accent);idleBrush=compositor.CreateColorBrush(neutral);
        ElementCompositionPreview.SetElementChildVisual(this,layer);
        Resize();
    }
    public void SetAccent(Color c,Color n){accent=c;neutral=n;if(accentBrush!=null)accentBrush.Color=c;if(idleBrush!=null)idleBrush.Color=n;}
    void Resize(){
        if(layer==null||compositor==null||ActualWidth<2*Edge||ActualHeight<1)return;
        if(Math.Abs(width-ActualWidth)<.5&&Math.Abs(height-ActualHeight)<.5)return;
        bool rebuild=Math.Abs(width-ActualWidth)>=.5||bars.Count==0;
        width=ActualWidth;height=ActualHeight;
        layer.Size=new Vector2((float)width,(float)height);
        layer.Clip=compositor.CreateInsetClip((float)Edge,0,(float)Edge,0);
        if(!rebuild){
            for(int i=0;i<count;i++)SetHeight(bars[i],bars[i].Properties.TryGetScalar("Level",out float level)==CompositionGetValueStatus.Succeeded?level:0);
            return;
        }
        pitch=Math.Max(4.5,(width-2*Edge)/(Capacity-Ahead-Behind-2));
        count=Math.Min(Capacity,(int)Math.Ceiling((width-2*Edge)/pitch)+Ahead+Behind);
        phase?.StopAnimation("Phase");
        layer.Children.RemoveAll();bars.Clear();
        phase=compositor.CreatePropertySet();
        phase.InsertScalar("Phase",0);
        originStep=step;
        // The wrap is entirely outside the visible interval. Positions always
        // differ by exactly one pitch, even when the dispatcher stalls.
        for(int i=0;i<count;i++){
            var v=compositor.CreateSpriteVisual();
            v.Properties.InsertScalar("Level",0);
            SetHeight(v,history[(head-Math.Max(0,i-Ahead)+Capacity)%Capacity]);
            var expression=compositor.CreateExpressionAnimation("Vector3(right - pitch * Mod(index + timeline.Phase, count), bar.Y, 0)");
            expression.SetScalarParameter("right",(float)(width-Edge+pitch*Ahead));
            expression.SetScalarParameter("pitch",(float)pitch);
            expression.SetScalarParameter("index",i);
            expression.SetScalarParameter("count",count);
            expression.SetReferenceParameter("timeline",phase);
            expression.SetReferenceParameter("bar",v.Properties);
            v.StartAnimation("Offset",expression);
            // Fade before either edge; never show a clipped or recycled bar.
            var alpha=compositor.CreateExpressionAnimation("bar.Alpha * Min(1, Max(0, (right - pitch * Mod(index + timeline.Phase, count) - left) / fade)) * Min(1, Max(0, (end - (right - pitch * Mod(index + timeline.Phase, count)) - 2.2) / fade))");
            alpha.SetScalarParameter("right",(float)(width-Edge+pitch*Ahead));
            alpha.SetScalarParameter("pitch",(float)pitch);
            alpha.SetScalarParameter("index",i);
            alpha.SetScalarParameter("count",count);
            alpha.SetScalarParameter("left",(float)Edge);
            alpha.SetScalarParameter("end",(float)(width-Edge));
            alpha.SetScalarParameter("fade",2.2f);
            alpha.SetReferenceParameter("timeline",phase);
            alpha.SetReferenceParameter("bar",v.Properties);
            v.StartAnimation("Opacity",alpha);
            bars.Add(v);layer.Children.InsertAtTop(v);
        }
        var motion=compositor.CreateScalarKeyFrameAnimation();
        motion.Duration=TimeSpan.FromSeconds(count*Period);
        motion.IterationBehavior=AnimationIterationBehavior.Forever;
        var linear=compositor.CreateLinearEasingFunction();
        motion.InsertKeyFrame(0,0,linear);motion.InsertKeyFrame(1,count,linear);
        phase.StartAnimation("Phase",motion);
    }
    void SetHeight(SpriteVisual v,float amp){
        v.Properties.InsertScalar("Level",amp);
        float h=(float)(2+Math.Pow(amp,1.65)*Math.Min(105,Math.Max(0,height-18)));
        v.Size=new Vector2(2.2f,h);
        v.Properties.InsertScalar("Y",(float)((height-h)/2));
        v.Brush=amp>.025?accentBrush:idleBrush;
        v.Properties.InsertScalar("Alpha",amp>.025?.95f:.32f);
    }
    public void Feed(float[] values,int length,bool running,bool moving){
        active=running;
        if(!running)incoming.Clear();
        else for(int i=0;i<length;i++){if(incoming.Count==Capacity)incoming.Dequeue();incoming.Enqueue(Math.Clamp(values[i],0,1));}
        long next=(long)(clock.Elapsed.TotalSeconds/Period);
        if(next<=step)return;
        if(next-step>Capacity)step=next-Capacity;
        // Keep samples aligned with the newest timeline interval, not a growing
        // queue of stale levels after a long drag.
        while(incoming.Count>Math.Max(4,next-step+2))incoming.Dequeue();
        while(step<next){
            float input=active?(incoming.Count>0?incoming.Dequeue():last*.88f):0;
            last=input;float amp=input<=.001f?0:Math.Clamp((20*MathF.Log10(input)+60)/60,0,1);
            envelope+=(amp-envelope)*(amp>envelope?.65f:.38f);
            head=(head+1)%Capacity;history[head]=envelope;step++;
            if(bars.Count>0){
                int slot=(int)((count-(step-originStep)%count)%count);
                SetHeight(bars[slot],envelope);
            }
        }
        // Ask for a composition commit during Win32's nested move/resize loop;
        // at most one async commit is outstanding.
        if(moving&&compositor!=null&&(pendingCommit==null||pendingCommit.Status!=Windows.Foundation.AsyncStatus.Started))
            pendingCommit=compositor.RequestCommitAsync();
    }
}
