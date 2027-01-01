// BT.709 limited-range video, matching the pinned x64 FFmpeg 9.1
// BGRA -> yuv420p conversion. Each pass binds just one NV12 plane.
Texture2D<uint4> frame : register(t0);
RWTexture2D<uint> yOut : register(u0);
RWTexture2D<uint2> uvOut : register(u1);

[numthreads(16,16,1)]
void packLuma(uint3 pos:SV_DispatchThreadID){
    uint w,h;
    frame.GetDimensions(w,h);
    uint2 p=pos.xy;
    if(p.x>=w||p.y>=h)return;
    uint3 bgr=frame[p].xyz;
    yOut[p] = 16 + ((2032*bgr.x+20127*bgr.y+5983*bgr.z+16640)>>15);
}
int2 pair(int x,int y){
    int3 p=int3(frame[int2(x,y)].xyz)+int3(frame[int2(x+1,y)].xyz);
    int u=14392*p.x-11094*p.y-3298*p.z;
    int v=-1320*p.x-13073*p.y+14392*p.z;
    return 8192+((int2(u,v)+512)>>10);
}
[numthreads(16,16,1)]
void packChroma(uint3 pos:SV_DispatchThreadID){
    uint w,height;
    frame.GetDimensions(w,height);
    int h=int(height);
    int2 p=int2(pos.xy)*2;
    if(p.x>=int(w)||p.y>=h)return;
    // Separable cubic sampling: coalesce repeated edge rows first. The
    // x64 vertical filter truncates products individually except for
    // the last chroma row, which retains all fractional bits.
    static const int tap[8]={-58,-172,492,1786,1786,492,-172,-58};
    int2 sum=0;
    bool tail=p.y==h-2;
    [unroll]for(int i=0;i<8;i++){
        int y=p.y+i-3;
        if(y<0||y>=h)continue;
        int k=tap[i];
        if(y==0)k=p.y==0?2048:-230;
        if(y==h-1)k=tail?2048:-230;
        int2 value=pair(p.x,y)*k;
        sum+=tail?value:(value>>15);
    }
    int2 uv=tail?((sum+131072)>>18):((sum+7)>>3);
    uvOut[pos.xy]=uint2(clamp(uv,0,255));
}
