// Each pass consumes the previous full-resolution texture. Integer interpolation
// matches ShutterFilter, including half-even rounding and premultiplied alpha.
Texture2D<uint4> source : register(t0);
Texture2D<uint2> coordinates : register(t1);
RWTexture2D<uint4> destination : register(u0);

int4 sampleAt(uint x, uint y)
{
    uint2 p = uint2(x, y) & 0xffff;
    int wx = x >> 16, wy = y >> 16;
    int4 a = source[p] * (64 - wx) + source[p + uint2(1, 0)] * wx;
    int4 b = source[p + uint2(0, 1)] * (64 - wx) + source[p + uint2(1, 1)] * wx;
    return a + (((b - a) * wy + 16384) >> 15);
}

[numthreads(16, 16, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    uint width, height;
    source.GetDimensions(width, height);
    if (id.x >= width || id.y >= height) return;
    uint2 x = coordinates[uint2(id.x, 0)];
    uint2 y = coordinates[uint2(id.y, 1)];
    int4 sum = sampleAt(x.x, y.x) + sampleAt(x.y, y.y);
    destination[id.xy] = (sum + 63 + ((sum >> 7) & 1)) >> 7;
}
