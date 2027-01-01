// All color channels are linear arithmetic on the stored BGRA bytes, matching
// the non-sRGB render target of the original compositor.
cbuffer Scene : register(b0) {
    float4 canvas;  // output pixels, video pixels
    float4 frame;   // unzoomed video rectangle
    float4 crop;    // normalized source bounds
    float4 pose;    // camera gain, offset x/y, continuous corner radius
    float4 border;
    float4 effects; // border width, fill kind, shadow strength, physical
    float4 base;
    float4 accent;
    float4 light;
    float4 shadow;
    float4 art;
    float4 blurInfo;
    float4 maskWindow, maskRepeat, ringWindow, ringRepeat;
    float4 scan, origin;
    uint4 phase;
};
Texture2D<uint4> source : register(t0);
Texture2D<uint4> backdrop : register(t1);
Texture2D<uint4> live : register(t2);
Texture2D<uint4> edgeAlpha : register(t3);
RWTexture2D<uint4> target : register(u0);

float2 scanAt(float2 xy,float first) {
    precise float y=xy.y*scan.w+origin.x;
    // The rasterizer begins a new 127-texel batch after its fixed-size
    // row buffer is filled. Compute the first coordinate at float precision.
    float start=max(first+0.5,scan.x);
    if(first>0 && pose.w>0)start+=255*floor(max(0,xy.x-start)/255);
    start+=127*floor(max(0,xy.x-start)/127);
    precise float x=start*scan.z+origin.y;
    int integral=(int)floor(x);
    precise float fraction=(x-integral)*65536;
    uint f=(uint(fraction)<<16)+uint(frac(fraction)*65536);
    uint delta=(uint)max(0,xy.x-start);
    // delta fits in 14 bits. Two 16-bit products retain all 32.32
    // fractions even where a float rounds up to the next 1/16 boundary.
    uint a=delta*(phase.z&65535)+(f&65535);
    uint b=delta*(phase.z>>16)+(f>>16)+(a>>16);
    uint lo=b<<16;
    uint hi=uint(integral)+delta*phase.w+(b>>16);
    return float2(int(hi)+(lo>>28)/16.0,y);
}
float4 bilinear(Texture2D<uint4> tex, float2 xy, float2 dims) {
    float2 p = clamp(xy - 0.5, 0.0, dims - 1.0);
    uint2 a = (uint2)p;
    uint2 b = min(a+1, (uint2)dims-1);
    // The old rasterizer truncates both interpolation fractions to 4 bits.
    float2 f = floor((p-a)*16.0)/16.0;
    float4 top = lerp((float4)tex[a], (float4)tex[uint2(b.x,a.y)], f.x);
    float4 bottom = lerp((float4)tex[uint2(a.x,b.y)], (float4)tex[b], f.x);
    return floor(lerp(top, bottom, f.y));
}
float2 cover(float2 uv,float4 rect) {
    float2 size = rect.zw-rect.xy;
    float ratio = canvas.x/canvas.y;
    float2 sampled = min(size, size.yx * float2(ratio,1/ratio));
    return (rect.xy+rect.zw)*0.5 + (uv-0.5)*sampled;
}

// One of the two mirrored Bezier spans in each corner.
// Bernstein controls (1,0),(.60,0),(.36,0),(.18,.18).
float2 bezier(float t) {
    return float2(1+t*(-1.2+t*(0.48-0.1*t)),0.18*t*t*t);
}
float2 derivative(float t) {
    return float2(-1.2+t*(0.96-0.3*t),0.54*t*t);
}
float contourAt(float2 p,float4 bounds,float d) {
    float2 side = min(p-bounds.xy,bounds.zw-p);
    float2 q = float2(max(side.x,side.y),min(side.x,side.y));
    if(d<=0 || q.x>=d) return q.y;
    q /= d;
    float t = saturate((1-q.x)/0.82);
    // Orthogonal projection onto the actual cubic, not a circular fillet.
    [unroll] for(int i=0;i<6;++i){
        float2 v=derivative(t);
        float2 diff=bezier(t)-q;
        float2 a=float2(0.96-0.6*t,1.08*t);
        t=saturate(t-dot(diff,v)/max(0.02,dot(v,v)+dot(diff,a)));
    }
    float2 tangent=derivative(t);
    return d*dot(q-bezier(t),normalize(float2(tangent.y,-tangent.x)));
}

float contour(float2 p) {
    return contourAt(p,frame,pose.w*1.62);
}
float tangentSin(float x,float y,float r,float dx,float dy) {
    float square=x*x+y*y;
    float s=sqrt(max(0,square-r*r));
    return (r*(x*dx+y*dy)+s*(x*dy-y*dx))/max(square,0.0001);
}
// Shared directional shadow for the scene frame and a moving camera.
// p is relative to the centre; extent excludes the rounded corners.
float physicalFalloff(float2 p,float2 extent,float r,float overlap,float4 lamp,float softness) {
    float2 q=abs(p)-extent;
    if (any(q>=r+lamp.z) || (all(q<r-overlap) && any(q<=0))) return 0;
    float distance=length(max(q,0))-r;
    if (distance>=lamp.z || distance < -overlap) return 0;
    float2 dir=float2(p.x<0?-lamp.x:lamp.x,p.y<0?-lamp.y:lamp.y);
    float t=max(0,distance)/lamp.z;
    float spread=(0.095+0.45*t*t)*softness;
    if (((q.x>r && dir.x < -spread) || (q.y>r && dir.y < -spread)) && distance>=lamp.w) return 0;
    float a=tangentSin(q.y>r || q.x<=0 ? q.x+2*extent.x : q.x,q.y,r,dir.x,dir.y);
    float b=tangentSin(q.x>r || q.y<=0 ? q.y+2*extent.y : q.y,q.x,r,dir.y,dir.x);
    float u=saturate(0.5+0.5*min(a,b)/spread);
    float blocked=u*u*(3-2*u);
    float nearContact=saturate(1-distance/lamp.w);
    return (1-t)*(1-t)*lerp(0.24*nearContact*nearContact,1,blocked);
}
float physicalTap(float2 cell) {
    float2 spacing=canvas.xy/shadow.zw;
    float2 p=(cell+0.5)*spacing-(frame.xy+frame.zw)*0.5;
    float r=pose.w;
    float2 extent=(frame.zw-frame.xy)*0.5-r;
    float overlap=2*max(spacing.x,spacing.y)+0.05*r;
    float opacity=physicalFalloff(p,extent,r,overlap,light,shadow.x);
    return floor(opacity*(255*0.60*effects.z)+0.5);
}
float physical(float2 p) {
    float2 xy=clamp(p*shadow.zw/canvas.xy -0.5,0,shadow.zw-1);
    float2 a=floor(xy);
    float2 b=min(shadow.zw-1,a+1);
    float2 f=floor((xy-a)*16)/16;
    return floor(lerp(lerp(physicalTap(a),physicalTap(float2(b.x,a.y)),f.x),
        lerp(physicalTap(float2(a.x,b.y)),physicalTap(b),f.x),f.y));
}

// Gaussian integral over one horizontal chord of the original contour.
// The normal CDF approximation is accurate to < 8e-8 (Abramowitz-Stegun).
float normalCdf(float x) {
    float t=1/(1+0.2316419*abs(x));
    float y=t*(0.319381530+t*(-0.356563782+t*(1.781477937+t*(-1.821255978+t*1.330274429))));
    float tail=0.3989422804*exp(-0.5*x*x)*y;
    return x<0 ? tail : 1-tail;
}
float insetAt(float y) {
    float d=pose.w*1.62;
    if(y>=d || d<=0) return 0;
    float f=saturate(y/d);
    if(f<=0.18) return d*bezier(pow(f/0.18,1.0/3.0)).x;
    float t=(1-f)/0.82;
    [unroll] for(int j=0;j<5;++j) t=saturate(t-(bezier(t).x-f)/derivative(t).x);
    return d*bezier(t).y;
}
float gaussian(float2 p,float sigma,float shift) {
    p.y-=shift;
    float2 side=min(p-frame.xy,frame.zw-p);
    if (any(side < -5*sigma)) return 0;
    if (all(side>5*sigma+pose.w*1.62)) return 1;
    if (side.y>5*sigma+pose.w*1.62)
        return normalCdf((frame.z-p.x)/sigma)-normalCdf((frame.x-p.x)/sigma);
    if (side.x>5*sigma+pose.w*1.62)
        return normalCdf((frame.w-p.y)/sigma)-normalCdf((frame.y-p.y)/sigma);
    // Integrate the vertical coordinate in pixel cells with exact Gaussian
    // weights. The five-sigma bound discards less than 0.00015 of a byte.
    float y0=max(frame.y,p.y-5*sigma);
    float y1=min(frame.w,p.y+5*sigma);
    float stepY=canvas.y/art.y;
    float previous=normalCdf((y0-p.y)/sigma);
    float total=0;
    [loop] for(float y=y0;y<y1;y+=stepY){
        float hi=min(y+stepY,y1);
        float mid=(y+hi)*0.5;
        float off=insetAt(min(mid-frame.y,frame.w-mid));
        float high=normalCdf((hi-p.y)/sigma);
        total+=(high-previous)*(normalCdf((frame.z-off-p.x)/sigma)-normalCdf((frame.x+off-p.x)/sigma));
        previous=high;
    }
    return saturate(total);
}
float noise(uint2 id) {
    uint a=id.x^id.y;
    uint n=((a&1)<<5)|((id.y&1)<<4)|((a&2)<<2)|((id.y&2)<<1)|((a&4)>>1)|((id.y&4)>>2);
    return (float(n)-31.5)/64.0;
}

[numthreads(16,16,1)]
void artwork(uint3 id:SV_DispatchThreadID) {
    if (any(id.xy >= (uint2)art.xy)) return;
    float2 uv=(id.xy+0.5)/art.xy;
    float2 p=uv*canvas.xy;
    float4 rgba=float4(base.rgb,255);
    if (effects.y==1){
        float2 axis=canvas.xy*float2(0.82,1);
        float t=saturate(dot(p-float2(canvas.x*0.09,0),axis)/dot(axis,axis));
        float4 mix=lerp(base,accent,t);
        float n=noise(id.xy);
        rgba.rgb=round(lerp(base.rgb,mix.rgb,mix.a/255)+n);
        float amount=82*saturate(1-length(p-canvas.xy*float2(0.87,-0.12))/(canvas.x*0.72));
        rgba.rgb=round(lerp(rgba.rgb,float3(229,236,255),amount/255)+n);
    }else if(effects.y==2 && art.z>0){
        float4 picture=bilinear(source,scanAt(id.xy+0.5,0),art.zw);
        rgba.rgb=picture.rgb+floor(base.rgb*((256-picture.a)/256));
    }else if(effects.y==3){
        rgba=float4(float3(16,10,12)*(68.0/255.0),68);
    }
    // Split-screen artwork keeps wallpaper RGB and shadow coverage separate.
    float3 clean=rgba.rgb;
    if(ringWindow.w>0) rgba=0;
    if(effects.z>0){
        if(effects.w>0){
            float alpha=physical(p);
            rgba=floor(round(rgba)*((256-alpha)/256));
            rgba.a+=alpha;
        }else{
            float a=gaussian(p,30*shadow.y,19*shadow.y)*floor(255*effects.z*0.69)/255;
            float b=gaussian(p,6*shadow.y,3*shadow.y)*floor(255*effects.z*0.50)/255;
            float aa=round(255*a),ab=round(255*b);
            rgba=floor(round(rgba)*((256-aa)/256));
            rgba.a+=aa;
            rgba=floor(rgba*((256-ab)/256));
            rgba.a+=ab;
        }
    }
    if(ringWindow.w>0) rgba.rgb=clean;
    target[id.xy]=(uint4)round(clamp(rgba,0,255));
}

// In a split the two passes use the same full-canvas coordinates, both
// beneath the desktop and beyond it. Blur is the current video, not the
// shadow texture or a repeated row of the completed frame.
float3 splitBackground(float2 pixel,Texture2D<uint4> blurred) {
    float2 uv=pixel/canvas.xy;
    float3 color=bilinear(backdrop,all(art.xy==canvas.xy)?pixel:uv*art.xy,art.xy).rgb;
    if(effects.y==3) color+=bilinear(blurred,uv*blurInfo.xy,blurInfo.xy).rgb*(1-68./255.);
    return color;
}

// 3 convolved 9-wide windows match the original sigma 5 image filter.
static const float blurKernel[13]={61,60,57,52,45,36,28,21,15,10,6,3,1};
[numthreads(16,16,1)]
void blurX(uint3 id:SV_DispatchThreadID) {
    if (any(id.xy >= (uint2)blurInfo.xy)) return;
    float3 sum=0;
    float total=0;
    [loop] for(int i=-12;i<=12;++i){
        float2 xy=clamp(float2(id.xy)+float2(i,0),0,blurInfo.xy-1);
        float2 at=cover((xy+0.5)/blurInfo.xy,crop*canvas.zwzw);
        float w=blurKernel[abs(i)];
        sum+=bilinear(source,at,canvas.zw).rgb*w;
        total+=w;
    }
    target[id.xy]=uint4(round(sum/total),255);
}
[numthreads(16,16,1)]
void blurY(uint3 id:SV_DispatchThreadID) {
    if (any(id.xy >= (uint2)blurInfo.xy)) return;
    float3 sum=0;
    float total=0;
    [loop] for(int i=-12;i<=12;++i){
        int2 xy=int2(id.x,clamp(int(id.y)+i,0,int(blurInfo.y)-1));
        float w=blurKernel[abs(i)];
        sum+=source[xy].rgb*w;
        total+=w;
    }
    target[id.xy]=uint4(round(sum/total),255);
}

// Four subpixel scan lines preserve the vertical coverage grid of the
// reference path raster. Each scan line integrates the exact Bezier chord.
float clipAlpha(float2 p,float dist) {
    if (dist>=1) return 1;
    if (dist<=-1) return 0;
    float sum=0;
    [unroll] for(int j=0;j<4;j++){
        float y=p.y+(j*0.25-0.375)/pose.x;
        float h=min(y-frame.y,frame.w-y);
        if(h>=0){
            float inset=insetAt(h);
            float left=(frame.x+inset-p.x)*pose.x;
            float right=(frame.z-inset-p.x)*pose.x;
            sum+=saturate(min(right,0.5)-max(left,-0.5));
        }
    }
    return sum*0.25;
}

// In straight spans every raster row or column is identical. The mask
// carries the exact clip in x and the possibly pre-clipped stroke in y.
float3 coverageAt(Texture2D<uint4> tex, uint2 pixel, float4 window, float4 repeatSpan) {
    int2 local=int2(pixel)-int2(window.xy);
    if(any(local<0)||any(local>=int2(window.zw)))return 0;
    local-=clamp(local-int2(repeatSpan.xy),0,int2(repeatSpan.zw));
    uint4 value=tex[local];
    return float3(value.xy/255.0,value.z+value.w*256);
}
float3 edgeAt(float2 p,uint2 pixel) {
    if(maskWindow.z>0)return coverageAt(edgeAlpha,pixel,maskWindow,maskRepeat);
    float d=contour(p)*pose.x;
    float alpha=clipAlpha(p,d);
    return float3(alpha,alpha*saturate(effects.x*pose.x+0.5-abs(d)),0);
}
// Subpixel text on a neutral desktop can leave opposite red/blue lobes
// on either side of a stroke after 4:2:0 coding. Do not filter the luma,
// the background artwork, the webcam or any of the overlaid ink.
float spread(float3 c) {
    return max(c.x,max(c.y,c.z))-min(c.x,min(c.y,c.z));
}
float3 videoSample(float2 at) {
    float3 c=bilinear(source,at,canvas.zw).rgb;
    float strength=spread(c);
    float chroma=strength;
    [branch] if (blurInfo.w==0 || chroma<=6.0 || chroma>=80.0) return c;

    int2 p=clamp(int2(at),int2(0,0),int2(canvas.zw)-1);
    int first=max(0,int(crop.x*canvas.z));
    int last=min(int(canvas.z)-1,int(ceil(crop.z*canvas.z))-1);
    float rb=c.z-c.x;
    float lo=rb,hi=rb,dark=c.y,bright=c.y;
    float3 mean=c;
    // Sample neighbouring chroma cells, not just the next luma pixel.
    [unroll] for (int i=-4;i<=4;i+=2) {
        if (i==0) continue;
        float3 v=source[int2(clamp(p.x+i,first,last),p.y)].rgb;
        lo=min(lo,v.z-v.x);
        hi=max(hi,v.z-v.x);
        dark=min(dark,v.y);
        bright=max(bright,v.y);
        chroma=max(chroma,spread(v));
        mean+=v;
    }
    float opposed=smoothstep(2.,12.,min(-lo,hi));
    float edge=smoothstep(35.,85.,bright-dark);
    float amount=smoothstep(6.,11.,strength);
    float neutral=(1.-smoothstep(58.,80.,chroma))*(1.-smoothstep(13.,32.,spread(mean)*0.2));
    float luma=dot(c,float3(0.0722,0.7152,0.2126)); // BGRA
    return lerp(c,luma.xxx,opposed*edge*neutral*amount);
}
[numthreads(16,16,1)]
void compose(uint3 id:SV_DispatchThreadID) {
    if (any(id.xy >= (uint2)canvas.xy)) return;
    float2 p=(id.xy+0.5-pose.yz)/pose.x;
    float3 edge=edgeAt(p,id.xy);
    float coverage=edge.x;
    // The unfiltered rectangle bounds of DrawImage gate the coverage mask.
    if(any(p<frame.xy) || any(p>=frame.zw)) coverage=0;
    float3 color=0;
    if(coverage>0){
        color=videoSample(scanAt(id.xy+0.5,edge.z));
    }
    if(coverage<1 && blurInfo.z==0){
        float2 uv=p/canvas.xy;
        float3 background;
        if(ringWindow.w>0) {
            float2 outputPx=(id.xy+0.5)*ringWindow.z+ringWindow.xy;
            background=splitBackground(outputPx,live);
            if(effects.z>0) {
                float opacity=bilinear(backdrop,uv*art.xy,art.xy).a;
                background*=1-opacity/255;
            }
        } else {
            float4 bg=bilinear(backdrop,all(art.xy==canvas.xy)?p:uv*art.xy,art.xy);
            if(effects.y==3) bg.rgb+=bilinear(live,uv*blurInfo.xy,blurInfo.xy).rgb*(1-bg.a/255);
            background=bg.rgb;
        }
        color=lerp(background,color,coverage);
    }
    if(effects.x>0 && border.a>0){
        color=lerp(color,border.rgb,edge.y*border.a/255);
    }
    target[id.xy]=uint4(round(clamp(color,0,255)),255);
}


