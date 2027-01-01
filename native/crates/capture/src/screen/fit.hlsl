// Physical source resize around the capture centre. Only used when source and
// movie dimensions differ. Matching dimensions go through CopyResource.
struct Varying { float4 pos:SV_Position; float2 uv:TEXCOORD; };
Varying vs(uint id : SV_VertexID) {
    Varying v;
    v.uv = float2((id << 1) & 2, id & 2);
    v.pos = float4(v.uv * float2(2,-2) + float2(-1,1), 0, 1);
    return v;
}
Texture2D<float4> src : register(t0);
SamplerState bilinear : register(s0);
float4 ps(Varying v) : SV_Target {
    return src.Sample(bilinear, v.uv);
}
