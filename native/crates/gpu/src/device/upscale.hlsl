// Four convolutions of the pinned Anime4K v3.2 CNN x2 S residual model.
// Matrix * vector in the coefficient file is column-major. The features
// remain signed; only the final pixel shuffle returns to 8-bit BGRA.
cbuffer Model : register(b0) { float4 weights[256]; };
cbuffer Stage : register(b1) { int2 extent; uint layer; uint unused; };
Texture2D<uint4> screen : register(t0);
Texture2D<float4> features : register(t1);
RWTexture2D<float4> next : register(u0);
RWTexture2D<uint4> result : register(u1);

float4 project(uint k,float4 v) {
    return weights[k]*v.x + weights[k+1]*v.y + weights[k+2]*v.z + weights[k+3]*v.w;
}
int2 coord(int2 p) { return clamp(p, int2(0,0), extent-1); }
[numthreads(8,8,1)]
void srInput(uint3 id:SV_DispatchThreadID) {
    int2 p=int2(id.xy);
    if(any(p>=extent)) return;
    float4 acc=weights[36];
    [unroll] for(int i=0;i<9;i++) {
        int2 q=coord(p+int2(i/3-1,i%3-1));
        acc+=project(4*i, float4(screen[q].bgr/255.,0.));
    }
    next[p]=acc;
}

float4 splitConv(int2 p) {
    float4 acc=weights[layer+72];
    [unroll] for(int i=0;i<9;i++) {
        float4 v=features[coord(p+int2(i/3-1,i%3-1))];
        uint k=layer+4*i;
        acc+=project(k,max(v,0.))+project(k+36,max(-v,0.));
    }
    return acc;
}
[numthreads(8,8,1)]
void srHidden(uint3 id:SV_DispatchThreadID) {
    int2 p=int2(id.xy);
    if(any(p>=extent)) return;
    next[p]=splitConv(p);
}
[numthreads(8,8,1)]
void srOutput(uint3 id:SV_DispatchThreadID) {
    int2 p=int2(id.xy);
    if(any(p>=extent)) return;
    float4 d=clamp(splitConv(p)*218.,-40.,40.);
    float3 c=screen[p].rgb;
    [unroll] for(int i=0;i<4;i++) {
        int2 sub=int2(i%2,i/2);
        int2 q=coord(p+2*sub-1);
        float3 a=screen[int2(q.x,p.y)].rgb;
        float3 b=screen[int2(p.x,q.y)].rgb;
        float3 e=screen[q].rgb;
        float3 base=(c*9.+3.*(a+b)+e)/16.;
        // Bound the learned luma residual by the neighbouring stroke colors.
        // Flat UI fills stay exact, including white-on-black text margins.
        float3 lo=min(min(c,a),min(b,e));
        float3 hi=max(max(c,a),max(b,e));
        result[2*p+sub]=uint4(round(clamp(base+d[i],lo,hi)),255);
    }
}
