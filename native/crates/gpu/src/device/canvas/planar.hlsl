// One thread per native chroma sample. The FFmpeg reference truncates
// individual Q13 contributions *before* summing and clamping.
Texture2D<uint> planes : register(t0);
Texture2D<uint2> nv12 : register(t1);
RWTexture2D<uint4> video : register(u0);

uint4 convert(uint y, int3 bias) {
    int luma = ((int(y) - 16) * 9539) >> 13;
    return uint4(clamp(luma + bias, 0, 255), 255);
}
void quad(uint2 p,int u,int v) {
    int3 bias = int3((u * 16525) >> 13, ((u * -3209) >> 13) + ((v * -6660) >> 13), (v * 13075) >> 13);
    video[p] = convert(planes[p], bias);
    video[p+uint2(1,0)] = convert(planes[p+uint2(1,0)], bias);
    video[p+uint2(0,1)] = convert(planes[p+uint2(0,1)], bias);
    video[p+uint2(1,1)] = convert(planes[p+uint2(1,1)], bias);
}
[numthreads(16,16,1)]
void unpack(uint3 id : SV_DispatchThreadID) {
    uint w,h;
    video.GetDimensions(w,h);
    uint2 p = 2 * id.xy;
    if (p.x >= w || p.y >= h) return;
    uint2 uv = uint2(id.x + (id.y & 1) * (w / 2), h + id.y / 2);
    quad(p,int(planes[uv])-128,int(planes[uv+uint2(0,h/4)])-128);
}
[numthreads(16,16,1)]
void unpackNv12(uint3 id : SV_DispatchThreadID) {
    uint w,h;
    video.GetDimensions(w,h);
    uint2 p = 2 * id.xy;
    if (p.x >= w || p.y >= h) return;
    int2 uv = int2(nv12[id.xy]) - 128;
    quad(p,uv.x,uv.y);
}
