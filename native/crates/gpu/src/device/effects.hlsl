// Integers are stored in BGRA order, with straight opacity for the resolved
// scene and premultiplied alpha for the isolated foreground. All coordinates
// use pixel centers, including the protected direct-from-video detail patch.
cbuffer Optical : register(b0) {
    float4 resolution; // canvas.xy and video.zw
    float4 lensData;   // center, radius, magnification
    float4 glass;      // bend, shadow, amount, sweep travel
    float4 motion;     // drift, expansion, sampling scale
    float4 domain;     // integration rectangle
    float4 mode;       // foreground, first (frontmost), last, detail opacity
    float4 videoFrame; // unzoomed pixel rectangle
    float4 crop;
    float4 edgeRect;
    float4 camera;     // offset.xy, scale, safe margin
    uint4 gate;         // optional byte offset of the detail-exclusion bitset
};
Texture2D<uint4> baseImage : register(t0);
Texture2D<uint4> previous : register(t1);
Texture2D<uint4> dense : register(t2);
Texture2D<uint4> video : register(t3);
Texture2D<uint4> coverageMap : register(t4);
RWTexture2D<uint4> dest : register(u0);

float4 linearAt(Texture2D<uint4> pic,float2 xy,float2 bounds) {
    float2 p=clamp(xy-0.5,0,bounds-1);
    int2 a=(int2)p,b=min(a+1,(int2)bounds-1);
    float2 f=p-a;
    return lerp(lerp((float4)pic[a],(float4)pic[int2(b.x,a.y)],f.x),
                lerp((float4)pic[int2(a.x,b.y)],(float4)pic[b],f.x),f.y);
}
// Linear sampling of the resolved (already redacted) image. BGRA storage.
[numthreads(16,16,1)]
void click(uint3 id:SV_DispatchThreadID) {
    if(any(id.xy>=uint2(domain.zw))) return;
    uint2 pixel=uint2(domain.xy)+id.xy;
    float2 xy=float2(pixel)+0.5;
    float2 ray=xy-lensData.xy;
    float r=length(ray);
    float f=(r-lensData.z)/lensData.w;
    if(abs(f)>=4.0) { dest[pixel]=baseImage[pixel]; return; }
    float distance1080=r/glass.w;
    float amount=glass.x*exp(-0.5*f*f)*smoothstep(45.0,115.0,distance1080);
    float2 q=xy-ray*amount;
    float4 c=linearAt(baseImage,q,resolution.xy);
    float2 fringe=(f+float2(0.88,-1.62))*float2(1.45,1.30);
    float spread=abs(glass.x)*glass.y*dot(exp(-0.5*fringe*fringe),float2(47,34))
        *smoothstep(0.05,0.32,glass.z)*smoothstep(66.0,144.0,distance1080);
    if(spread>0.08) {
        float2 d=ray*(spread/max(1.0,r));
        float3 rgb=0;
        [unroll] for(int k=-1;k<=1;k++) {
            float2 tap=q+(k*0.35)*d;
            float3 v=float3(linearAt(baseImage,tap-d,resolution.xy).r,
                            linearAt(baseImage,tap,resolution.xy).g,
                            linearAt(baseImage,tap+d,resolution.xy).b);
            rgb+=v;
        }
        c.rgb=rgb/3.0;
    }
    dest[pixel]=uint4(c+0.5);
}
float4 sampleSettled(float2 xy) {
    if(glass.w>6) return linearAt(dense,xy-domain.xy,domain.zw);
    return linearAt(baseImage,xy,resolution.xy);
}
[numthreads(16,16,1)]
void sweep(uint3 id:SV_DispatchThreadID){
    if(any(id.xy>=uint2(domain.zw)))return;
    float2 xy=id.xy+domain.xy+0.5;
    float2 drift=motion.xy+(xy-lensData.xy+motion.xy)*(motion.z/motion.w);
    int n=clamp(int(ceil(2*max(abs(drift.x),abs(drift.y))))+1,13,192);
    float step=2.0/n;
    float3 energy=0;
    [loop]for(int i=0;i<n;i++){
        float3 c=linearAt(baseImage,xy+((i+0.5)*step-1)*drift,resolution.xy).rgb;
        energy+=c*c;
    }
    dest[id.xy]=uint4((uint3)(sqrt(energy/n)+0.5),255);
}
float shadowAt(float2 d,float radius){
    float sigma=min(1.24*radius,0.46*radius+0.36*min(resolution.x,resolution.y));
    float peak=glass.y*min(1,0.78*radius/sigma+0.15);
    float t=min(6,length(d-radius*float2(0.26,0.30))*2/sigma);
    static const float curve[7]={1,0.882,0.607,0.325,0.135,0.044,0};
    uint k=min(5,(uint)t);
    return lerp(round(255*peak*curve[k]),round(255*peak*curve[k+1]),t-k)/255;
}
float4 through(float2 d,float r,bool detailAllowed){
    float edge=saturate((r-0.76)/0.24);
    float r4=r*r*r*r;
    float r10=r4*r4*r*r;
    float curve=smoothstep(0.76,0.88,r)*r10*r10*glass.x;
    float2 ray=d*motion.w;
    float2 q=lensData.xy+ray*(1-0.201*curve)-motion.xy;
    float4 c=sampleSettled(q);
    if(mode.x>0)return c;
    float2 disp=ray*(0.021*curve);
    if(curve!=0){
        c.b=sampleSettled(q+disp).b;
        c.r=sampleSettled(q-disp).r;
    }
    if(glass.w>0.25 && glass.w<=6){
        float2 speed=motion.xy+d*motion.z;
        float3 energy=c.rgb*c.rgb;
        [loop]for(int j=1;j<=6;j++){
            float2 tap=speed*(j/6.0);
            float3 a=linearAt(baseImage,q-tap,resolution.xy).rgb;
            float3 b=linearAt(baseImage,q+tap,resolution.xy).rgb;
            energy+=a*a+b*b;
        }
        c.rgb=sqrt(energy/13.0);
    }
    float light=0.5-dot(d/lensData.z,float2(0.354,0.354));
    float bevel=edge*edge*edge;
    float fresnel=bevel*bevel;
    float rim=smoothstep(0.994,1.0,r);
    float spec=light*light*light*light;
    float warm=(1-light)*(1-light);
    c.rgb*=1-(0.095*bevel+0.17*fresnel)*glass.z;
    c.rgb+=255*glass.z*((0.11*fresnel+0.43*rim)*spec+0.04*rim+float3(0.63,0.79,1.0)*warm*(0.07*bevel+0.29*rim));
    if(detailAllowed && mode.w>0 && r<0.72){
        float2 pos=(lensData.xy+d/lensData.w-camera.xy)/camera.z;
        if(all(pos>=videoFrame.xy+camera.w)&&all(pos<videoFrame.zw-camera.w)){
            float2 uv=(pos-videoFrame.xy)/(videoFrame.zw-videoFrame.xy);
            float2 src=lerp(crop.xy,crop.zw,uv)*resolution.zw;
            float3 nativeColor=linearAt(video,src,resolution.zw).rgb;
            c.rgb=lerp(c.rgb,nativeColor,mode.w*saturate((1-r/0.72)/0.18));
        }
    }
    return clamp(c,0,255);
}
uint packedByte(uint x, uint y) {
    return coverageMap[uint2(x >> 2, y)][x & 3];
}
uint edgeAlpha(uint2 p) {
    uint4 ab=coverageMap[uint2(0,p.y)];
    uint4 cd=coverageMap[uint2(1,p.y)];
    uint a=ab.x+256*ab.y;
    uint b=ab.z+256*ab.w;
    uint c=cd.x+256*cd.y;
    uint d=cd.z+256*cd.w;
    if(p.x<a || p.x>=d) return 0;
    if(p.x>=b && p.x<c) return 255;
    return packedByte(8+p.x-a-(p.x>=c ? c-b : 0),p.y);
}
bool allowed(uint2 p) {
    if (gate.x==0) return true;
    uint bits=packedByte(gate.x+(p.x>>3),p.y);
    return (bits & (1u<<(p.x&7)))==0;
}
[numthreads(16,16,1)]
void lens(uint3 id:SV_DispatchThreadID){
    uint2 p=id.xy;
    if(any(p>=uint2(resolution.xy)))return;
    float2 d=float2(p)+0.5-lensData.xy;
    float4 back=previous[p];
    float available=mode.y>0?1:back.a/255;
    if(mode.x==0 && glass.y>0)back.rgb*=1-available*shadowAt(d,lensData.z);
    float dist=length(d);
    float coverage=0;
    int2 local=int2(p)-int2(edgeRect.xy);
    if(all(local>=0)&&all(local<int2(edgeRect.zw)))coverage=edgeAlpha(uint2(local))/255.0;
    if(coverage>0&&available>0){
        float4 lit=through(d,dist/lensData.z,allowed(uint2(local)));
        float opacity=coverage*available;
        back.rgb=lit.rgb*opacity+back.rgb*(1-lit.a*opacity/255);
        available*=1-coverage;
    }
    if(mode.z>0&&mode.x>0&&available>0){
        float4 ink=baseImage[p];
        back.rgb=ink.rgb*available+back.rgb*(1-ink.a*available/255);
    }
    dest[p]=uint4(round(clamp(back.rgb,0,255)),mode.z>0?255:round(255*available));
}
float easeStop(uint k) {
    float u=k/8.0;
    return round(255*u*u*(3-2*u));
}
[numthreads(16,16,1)]
void spot(uint3 id:SV_DispatchThreadID){
    uint2 p=id.xy;
    if(any(p>=uint2(resolution.xy)))return;
    if(gate.y!=0){
        uint a=packedByte(p.x,p.y);
        // Same integer carry as the ordinary full-frame black sprite.
        uint4 bg=baseImage[p];
        dest[p]=uint4(0,0,0,a)+((bg*(256-a))>>8);
        return;
    }
    float2 d=float2(p)+0.5-lensData.xy;
    float2 radii=lensData.zw;
    float r=length(d/radii);
    float feather=glass.x;
    float mask=0;
    if(feather>0){
        float u=saturate((r-1)/feather+0.5)*8;
        uint k=min(7,(uint)u);
        mask=lerp(easeStop(k),easeStop(k+1),u-k)/255;
    }else{
        float2 grad=d/(radii*radii);
        mask=saturate(0.5+(r-1)*r/max(0.000001,length(grad)));
    }
    float alpha=round(mask*glass.y);
    float3 color=(float3)baseImage[p].rgb;
    dest[p]=uint4(round(color*(1-alpha/255)),255);
}
