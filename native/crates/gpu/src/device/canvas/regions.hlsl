
// An active blur has no opacity ramp. Only the outline is antialiased.
// The original projected scene is not its input.
// art: region LTRB, light: source XY + width/height,
// accent: output scissor origin and extent, blurInfo.xy: low-res grid,
// blurInfo.z: stage (1 horizontal, 2 vertical, 3 blur, 4 magnifier, 5 border).
// For stage 3, base is the unclipped mark in LTRB and blurInfo.w is its radius.
float regionWeight(int i) {
    int j=abs(i);
    return j==0?19:j==1?18:j==2?15:j==3?10:j==4?6:j==5?3:1;
}
[numthreads(16,16,1)]
void regionPass(uint3 id:SV_DispatchThreadID) {
    if (any(id.xy>=(uint2)accent.zw)) return;
    uint stage=(uint)blurInfo.z;
    if (stage<=2) {
        // sigma 2.5, three 5-wide box kernels convolved once per axis.
        float3 sum=0;
        [loop] for(int k=-6;k<=6;k++) {
            int2 pix=clamp(int2(id.xy)+(stage==1?int2(k,0):int2(0,k)),0,int2(blurInfo.xy)-1);
            float3 sampleColor;
            if(stage==1) {
                float2 xy=light.xy+((pix+0.5)/blurInfo.xy)*light.zw;
                sampleColor=bilinear(source,xy,canvas.zw).rgb;
            } else sampleColor=source[pix].rgb;
            sum+=sampleColor*regionWeight(k);
        }
        target[id.xy]=uint4(round(sum/125),255);
        return;
    }
    uint2 pixel=id.xy+(uint2)accent.xy;
    float2 p=(pixel+0.5-pose.yz)/pose.x;
    float3 frameEdge=edgeAt(p,pixel);
    float clip=frameEdge.x;
    if(clip<=0 && frameEdge.y<=0)return;
    float3 color=backdrop[pixel].rgb;
    if(stage==5){
        color=lerp(color,border.rgb,frameEdge.y*border.a/255);
    } else {
        float2 extent=art.zw-art.xy;
        float2 uv=(p-art.xy)/extent;
        if(stage==3) {
            if(any(p<art.xy)||any(p>=art.zw))return;
            if(blurInfo.w>0) {
                float2 corner=blurInfo.w-min(p-base.xy,base.zw-p);
                if(all(corner>0))
                    clip*=saturate(0.5+(blurInfo.w-length(corner))*pose.x);
            }
            color=lerp(color,bilinear(live,uv*blurInfo.xy,blurInfo.xy).rgb,clip);
        } else {
            float mask,stroke,first=0;
            if(ringWindow.z>0){
                float3 ring=coverageAt(live,pixel,ringWindow,ringRepeat);
                mask=ring.x;
                stroke=ring.y;
                first=ring.z;
                clip=1;
            }else{
                float edge=contourAt(p,art,min(extent.x,extent.y)*0.5)*pose.x;
                mask=saturate(edge+0.5);
                stroke=saturate(shadow.y*pose.x+0.5-abs(edge));
            }
            if(any(p<art.xy)||any(p>=art.zw))mask=0;
            float2 at=scanAt(pixel+0.5,first);
            if(mask>0)color=lerp(color,videoSample(at),mask*clip);
            color=lerp(color,base.rgb,stroke*clip*base.a/255);
        }
    }
    target[pixel]=uint4(round(clamp(color,0,255)),255);
}
