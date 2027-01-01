// The NVIDIA video path receives luminance only. Preserve the original
// 4:4:4 chroma and bound overshoot on high-contrast text and fine outlines.
Texture2D<uint4> src : register(t0);
Texture2D<float4> vsr : register(t1);
RWTexture2D<uint4> dst : register(u0);
[numthreads(16,16,1)]
void rtxMerge(uint3 id : SV_DispatchThreadID) {
    uint w,h;
    src.GetDimensions(w,h);
    if (any(id.xy>=uint2(w,h)*2)) return;
    float2 p=clamp((id.xy+0.5)*0.5-0.5,0,float2(w-1,h-1));
    uint2 a=(uint2)p,b=min(a+1,uint2(w-1,h-1));
    float2 f=frac(p);
    float3 tl=src[a].rgb,tr=src[uint2(b.x,a.y)].rgb;
    float3 bl=src[uint2(a.x,b.y)].rgb,br=src[b].rgb;
    float3 base=lerp(lerp(tl,tr,f.x),lerp(bl,br,f.x),f.y);
    float3 lo=min(min(tl,tr),min(bl,br)),hi=max(max(tl,tr),max(bl,br));
    float delta=vsr[id.xy].g*255.-dot(base,float3(0.0722,0.7152,0.2126));
    dst[id.xy]=uint4(round(clamp(base+delta,lo,hi)),255);
}
