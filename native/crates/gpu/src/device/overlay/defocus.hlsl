// Three complete box windows, fused without intermediate quantization.
// A kernel coefficient counts bounded triples summing to the tap index.
cbuffer Defocus : register(b0) {
    uint window;
    uint radius;
    uint divisor;
    uint vertical;
    uint2 extent;
    uint2 padding;
};
Texture2D<uint4> source : register(t0);
RWTexture2D<uint4> target : register(u0);
groupshared uint4 row[512];
int triCount(int n) {
    n = max(n+1,0);
    return n*(n+1)/2;
}
uint kernel(int n) {
    int w = int(window);
    return triCount(n) - 2*triCount(n-w) - triCount(n-w-(1-(w&1)));
}
[numthreads(128,1,1)]
void defocus(uint3 id: SV_DispatchThreadID,uint lane:SV_GroupIndex) {
    uint w=extent.x,h=extent.y;
    int2 p=int2(id.xy);
    int2 step=int2(1,0);
    if(vertical!=0) { p=p.yx; step=step.yx; }
    for(uint i=lane;i<128+2*radius;i+=128) {
        int2 q=p+step*(int(i)-int(lane)-int(radius));
        // Reserve capacity can exceed the live mask. Preserve transparent halos.
        row[i]=all((uint2)q<extent)?source.Load(int3(q,0)):uint4(0,0,0,0);
    }
    GroupMemoryBarrierWithGroupSync();
    if(p.x>=int(w)||p.y>=int(h))return;
    uint4 result=row[lane+radius]*kernel(radius);
    [loop]for(uint k=0;k<radius;k++){
        result+=(row[lane+k]+row[lane+2*radius-k])*kernel(k);
    }
    target[p]=(result+(divisor/2))/divisor;
}

