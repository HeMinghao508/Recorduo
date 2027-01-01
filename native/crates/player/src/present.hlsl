// Integer BGRA bytes from the compositor. Display scaling is owned by DXGI.
Texture2D<uint4> layer : register(t0);
float4 vertex(uint id : SV_VertexID) : SV_Position {
    float2 uv = float2((id << 1) & 2, id & 2);
    return float4(uv * float2(2,-2) + float2(-1,1), 0, 1);
}
float4 display(float4 pixel:SV_Position):SV_Target {
    uint4 c = layer.Load(int3(int2(pixel.xy), 0));
    return float4(c.bgr, 255) / 255.0;
}
