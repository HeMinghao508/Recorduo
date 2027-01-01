// Premultiplied BGRA atlas. One work item per destination pixel. The two
// swept intervals of a reversal add before blending with the completed scene.
struct Layer {
    float4 rect;
    float4 pivot;
    float4 inverse;
    float4 info;
    float4 axis;
    float4 translation;
};
cbuffer Overlay : register(b0) {
    float4 region;
    float4 mode;
    Layer a;
    Layer b;
    float4 ink;
    float4 geometry;
    float4 targets[16];
    float4 weights[4];
}
Texture2D<uint4> previous : register(t0);
Texture2D<uint4> first : register(t1);
Texture2D<uint4> second : register(t2);
RWTexture2D<uint4> dest : register(u0);

float4 sprite(Texture2D<uint4> tex, Layer layer, float2 xy) {
    float2 d=xy-layer.pivot.xy;
    float2 local=float2(dot(d,layer.inverse.xy),dot(d,layer.inverse.zw));
    float4 color=0;
    float count=layer.info.z;
    [loop] for(int k=0;k<count;k++){
        float scale=lerp(layer.pivot.z,layer.pivot.w,(k+0.5)/count);
        float2 t=(local/scale-layer.rect.xy)/(layer.rect.zw-layer.rect.xy);
        if(any(t<0)||any(t>=1)) continue;
        float2 pix=all(layer.rect.zw-layer.rect.xy==layer.info.xy)&&scale==1 ? local-layer.rect.xy:t*layer.info.xy;
        bool preciseWeights=layer.inverse.y!=0||layer.inverse.z!=0||count>1||layer.info.w!=1;
        if(!preciseWeights){
            precise float y=xy.y*layer.axis.w+layer.translation.x;
            float base=floor(layer.axis.y);
            precise float x=(xy.x-layer.axis.x)*layer.axis.z+(layer.axis.y-base);
            pix=float2(base+floor(x*16)/16,y);
        }
        float2 p=clamp(pix-0.5,0,layer.info.xy-1);
        uint2 x=(uint2)p;
        uint2 y=min(x+1,(uint2)layer.info.xy-1);
        float2 f=preciseWeights ? p-x : floor((p-x)*16)/16;
        float4 top=lerp((float4)tex[x],(float4)tex[uint2(y.x,x.y)],f.x);
        float4 bottom=lerp((float4)tex[uint2(x.x,y.y)],(float4)tex[y],f.x);
        float4 sampleColor=lerp(top,bottom,f.y);
        if(!preciseWeights) sampleColor=floor(sampleColor);
        // Equivalent storage precision to the F16 plus layer for scale.
        if(count>1) color=f16tof32(f32tof16(color+sampleColor/(255*count)));
        else color=sampleColor;
    }
    float4 straight=(count>1 ? round(255*color) : color);
    // Skia's plus pass rounds opacity to a byte, then applies the
    // 8-bit multiplication with a carry per independently drawn half.
    if(mode.x==0 && mode.y>0 && layer.info.w<1) return floor((round(straight)*floor(layer.info.w*255+0.5)+255)/256);
    return straight*layer.info.w;
}

// The island texture is rasterized once at the midpoint. Motion samples
// include the current label's changing width and have separate opacities.
float4 island(float2 xy) {
    float4 color=0;
    uint count=(uint)mode.y;
    [loop] for (uint k=0;k<count;k++){
        float4 r=targets[k];
        if(any(xy<r.xy)||any(xy>=r.zw))continue;
        float2 p=(xy-r.xy)/(r.zw-r.xy)*geometry.xy;
        float4 sampleColor;
        if(mode.w>0){
            sampleColor=first[min((uint2)p,(uint2)ceil(geometry.xy)-1)];
        } else {
            float2 q=clamp(p-0.5,0,ceil(geometry.xy)-1);
            uint2 x=(uint2)q;
            uint2 y=min(x+1,(uint2)ceil(geometry.xy)-1);
            float2 f=q-x;
            float4 top=lerp((float4)first[x],(float4)first[uint2(y.x,x.y)],f.x);
            float4 bottom=lerp((float4)first[uint2(x.x,y.y)],(float4)first[y],f.x);
            sampleColor=lerp(top,bottom,f.y);
        }
        color=f16tof32(f32tof16(color+sampleColor*(weights[k>>2][k&3]/(255*count))));
    }
    return 255*color;
}

[numthreads(16,16,1)]
void stamp(uint3 id:SV_DispatchThreadID) {
    if(mode.x==6){
        uint2 tile=uint2((id.z&31)*32,(id.z>>5)*33);
        uint4 meta=first[tile];
        uint2 p=meta.xz+(meta.yw<<8)+id.xy;
        if(any(p<(uint2)region.xy)||any(p>=(uint2)(region.xy+region.zw)))return;
        uint4 layer=first[tile+uint2(0,1)+id.xy];
        if(mode.y>0)dest[p]=layer;
        else if(any(layer))dest[p]=layer+((previous[p]*(256-layer.a))>>8);
        return;
    }
    if(any(id.xy>=(uint2)region.zw))return;
    uint2 pos=id.xy+(uint2)region.xy;
    float2 xy=pos+0.5;
    float4 c=0;
    if(mode.x==2){
        if(any(xy<a.rect.xy)||any(xy>=a.rect.zw))return;
        c=island(xy);
    }else if(mode.x==1){
        float d=length(xy-geometry.xy)-geometry.z;
        float coverage=geometry.w>0?saturate(geometry.w*0.5+0.5-abs(d)):saturate(0.5-d);
        c=ink*(ink.a*coverage/255);
        c.a=ink.a*coverage;
    }else{
        c=sprite(first,a,xy);
        if(mode.x==5){
            float4 stroke=previous[pos];
            c=stroke+floor(c*((256-stroke.a)/256));
        }else if(mode.y>0)c+=sprite(second,b,xy);
    }
    if(mode.z==0){
        float4 bg=previous[pos];
        if(mode.x==3){
            if(c.a==0)return;
            // Mono glyphs transform all channels alike. Resolve over the real
            // destination, including the repeated 8-bit darkening of shadows.
            float4 high=sprite(second,a,xy);
            float3 value=c.xxx;
            value+=(c.y-c.x)*saturate(bg.rgb/32);
            value+=(c.z-c.y)*saturate((bg.rgb-32)/64);
            value+=(high.x-c.z)*saturate((bg.rgb-96)/64);
            value+=(high.y-high.x)*saturate((bg.rgb-160)/64);
            value+=(high.z-high.y)*saturate((bg.rgb-224)/31);
            c=float4(value,bg.a);
        }else if(mode.x==1) c=round(c)+round(bg*((255-round(c.a))/255));
        else if(mode.x==4||mode.x==2||mode.y>0||a.inverse.y!=0||a.inverse.z!=0) c=round(c+bg*((255-c.a)/255));
        else { c=round(c); c+=floor(bg*((256-c.a)/256)); }
    }
    dest[pos]=(uint4)round(clamp(c,0,255));
}

// Horizontal cumulative sum on the velocity-aligned raster. The four
// channels remain exact integers through every inclusive prefix operation.
groupshared uint4 prefix[1024];
[numthreads(256,1,1)]
void integrate(uint3 gid:SV_GroupID,uint3 tid:SV_GroupThreadID) {
    uint width=(uint)region.z;
    uint y=gid.y;
    uint lane=tid.x;
    [unroll] for(uint k=0;k<4;k++){
        uint x=lane+256*k;
        prefix[x]=x<width?first[uint2(x,y)]:0;
    }
    GroupMemoryBarrierWithGroupSync();
    [unroll] for(uint shift=1;shift<1024;shift*=2){
        uint4 add[4];
        [unroll] for(uint j=0;j<4;j++){
            uint i=lane+256*j;
            add[j]=i>=shift?prefix[max(i,shift)-shift]:0;
        }
        GroupMemoryBarrierWithGroupSync();
        [unroll] for(uint m=0;m<4;m++) prefix[lane+256*m]+=add[m];
        GroupMemoryBarrierWithGroupSync();
    }
    float radius=(mode.w-1)*0.5;
    int inner=int(radius);
    float edge=radius-inner;
    [unroll] for(int n=0;n<4;n++){
        int x=(int)lane+256*n;
        if(x<(int)width) {
            int lo=x-inner-1;
            int hi=x+inner;
            float4 left=lo>=0?prefix[max(0,lo)]-first[int2(lo,y)]*edge:0;
            float4 right=prefix[min(hi,(int)width-1)];
            if(hi+1<(int)width) right+=first[int2(hi+1,y)]*edge;
            precise float4 product=(right-left)*mode.x;
            dest[int2(x,y)]=(uint4)(product+0.5);
        }
    }
}
