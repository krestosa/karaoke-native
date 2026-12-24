#include <aaudio/AAudio.h>
#include <jni.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <limits.h>
#include <time.h>
typedef struct {
    _Atomic uint64_t version, frames, last_ns;
    uint64_t count, gap_sum, gap_max, gap_min;
    int min_frames, max_frames;
} Stats;
static uint64_t ns(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (uint64_t)t.tv_sec*1000000000ull+t.tv_nsec;
}
static aaudio_data_callback_result_t data_cb(AAudioStream *stream,void *user,void *audio,int32_t frames) {
    (void)stream;(void)audio;
    Stats *s=user;
    uint64_t now=ns(),prev=atomic_load_explicit(&s->last_ns,memory_order_relaxed);
    if(prev){
        uint64_t gap=now-prev;s->gap_sum+=gap;
        if(gap>s->gap_max)s->gap_max=gap;
        if(gap<s->gap_min)s->gap_min=gap;
    }
    if(frames<s->min_frames)s->min_frames=frames;
    if(frames>s->max_frames)s->max_frames=frames;
    s->count++;
    atomic_fetch_add_explicit(&s->version,1,memory_order_seq_cst);
    atomic_fetch_add_explicit(&s->frames,frames,memory_order_relaxed);
    atomic_store_explicit(&s->last_ns,now,memory_order_relaxed);
    atomic_fetch_add_explicit(&s->version,1,memory_order_seq_cst);
    return AAUDIO_CALLBACK_RESULT_CONTINUE;
}
JNIEXPORT jstring JNICALL Java_com_karaoke_probe_ProbeActivity_probe(JNIEnv *env,jclass cls,jint requested,jboolean raw){
    (void)cls;
    char result[768];
    Stats stats={.gap_min=UINT64_MAX,.min_frames=INT_MAX};
    AAudioStreamBuilder *b=NULL;AAudioStream *s=NULL;
    aaudio_result_t rc=AAudio_createStreamBuilder(&b);
    if(rc!=AAUDIO_OK){snprintf(result,sizeof(result),"AAUDIO requested=%d create=%d",requested,rc);return (*env)->NewStringUTF(env,result);}
    AAudioStreamBuilder_setDirection(b,AAUDIO_DIRECTION_INPUT);
    AAudioStreamBuilder_setSampleRate(b,48000);
    AAudioStreamBuilder_setChannelCount(b,1);
    AAudioStreamBuilder_setFormat(b,AAUDIO_FORMAT_PCM_I16);
    AAudioStreamBuilder_setSharingMode(b,AAUDIO_SHARING_MODE_EXCLUSIVE);
    AAudioStreamBuilder_setPerformanceMode(b,AAUDIO_PERFORMANCE_MODE_LOW_LATENCY);
    AAudioStreamBuilder_setInputPreset(b,raw?AAUDIO_INPUT_PRESET_UNPROCESSED:AAUDIO_INPUT_PRESET_VOICE_RECOGNITION);
    AAudioStreamBuilder_setDataCallback(b,data_cb,&stats);
    if(requested>0)AAudioStreamBuilder_setFramesPerDataCallback(b,requested);
    rc=AAudioStreamBuilder_openStream(b,&s);
    AAudioStreamBuilder_delete(b);
    if(rc!=AAUDIO_OK){snprintf(result,sizeof(result),"AAUDIO requested=%d open=%d",requested,rc);return (*env)->NewStringUTF(env,result);}
    int rate=AAudioStream_getSampleRate(s),burst=AAudioStream_getFramesPerBurst(s);
    int share=AAudioStream_getSharingMode(s),perf=AAudioStream_getPerformanceMode(s);
    int cap=AAudioStream_getBufferCapacityInFrames(s),size=AAudioStream_setBufferSizeInFrames(s,144);
    rc=AAudioStream_requestStart(s);
    uint64_t age_sum=0,age_min=UINT64_MAX,age_max=0,age_count=0;
    if(rc==AAUDIO_OK){
        uint64_t end=ns()+3000000000ull;
        struct timespec delay={.tv_nsec=10000000};
        while(ns()<end){
            nanosleep(&delay,NULL);
            int64_t pos=0,t=0;
            if(AAudioStream_getTimestamp(s,CLOCK_MONOTONIC,&pos,&t)!=AAUDIO_OK)continue;
            uint64_t ver=atomic_load_explicit(&stats.version,memory_order_seq_cst);
            uint64_t frames=atomic_load_explicit(&stats.frames,memory_order_relaxed);
            uint64_t at=atomic_load_explicit(&stats.last_ns,memory_order_relaxed);
            if((ver&1)||ver!=atomic_load_explicit(&stats.version,memory_order_seq_cst)||!at||!frames||rate<=0)continue;
            int64_t age=(int64_t)at-t-((int64_t)frames-pos)*1000000000ll/rate;
            if(age>=0&&age<1000000000ll){uint64_t x=(uint64_t)age;age_sum+=x;age_count++;if(x<age_min)age_min=x;if(x>age_max)age_max=x;}
        }
    }
    int xruns=AAudioStream_getXRunCount(s);
    AAudioStream_requestStop(s);
    AAudioStream_close(s);
    snprintf(result,sizeof(result),"AAUDIO requested=%d start=%d rate=%d sharing=%s performance=%d burst=%d capacity=%d buffer=%d callbacks=%llu callback_frames=%d..%d gap_ms=%.2f/%.2f/%.2f age_ms=%.2f/%.2f/%.2f age_samples=%llu xruns=%d",
        requested,rc,rate,share==AAUDIO_SHARING_MODE_EXCLUSIVE?"exclusive":"shared",perf,burst,cap,size,
        (unsigned long long)stats.count,stats.count?stats.min_frames:0,stats.max_frames,
        stats.count>1?stats.gap_min/1e6:0.,stats.count>1?stats.gap_sum/((stats.count-1)*1e6):0.,stats.gap_max/1e6,
        age_count?age_min/1e6:-1.,age_count?age_sum/(age_count*1e6):-1.,age_count?age_max/1e6:-1.,(unsigned long long)age_count,xruns);
    return (*env)->NewStringUTF(env,result);
}
