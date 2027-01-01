// "source" is the fully exposed screen with cursor and marks. "live" is
// the unscaled camera. Fit the whole screen in its pane and cover the camera
// pane by a centred crop. Never squeeze either source to the pane's aspect.
float webcamDistance(float2 p,float2 halfSize,float radius) {
    float2 q=abs(p)-halfSize+radius;
    return min(max(q.x,q.y),0)+length(max(q,0))-radius;
}
// Match the 384px Skia inset tile in native/webcam/shadow.rs. Measure
// distances in camera space so light and softness follow every shutter tap.
float webcamShadow(float2 rel,float2 ext,float rad) {
    float side=min(ext.x,ext.y);
    float softness=maskRepeat.z;
    if(maskRepeat.w>0) {
        float4 lamp=float4(maskRepeat.xy,0.35*side,0.055*side);
        float overlap=2*side/384+0.05*rad;
        return 0.60*physicalFalloff(rel,ext*0.5-rad,rad,overlap,lamp,softness);
    }
    rel.y-=0.045*side;
    float sigma=0.064*side*softness;
    float2 edge=abs(rel)-ext*0.5;
    if(any(edge>4*sigma))return 0;
    // A flat edge has a Gaussian CDF profile. Correct the profile around
    // convex corners, where less of the blur kernel falls inside the inset.
    float d=webcamDistance(rel,ext*0.5,rad);
    float bend=saturate(0.5+(min(edge.x,edge.y)+rad)/(2*sigma));
    float curved=normalCdf(-d/sigma-bend*0.5*sigma/max(rad,sigma));
    float square=normalCdf(-edge.x/sigma)*normalCdf(-edge.y/sigma);
    return (206.0/255)*lerp(square,curved,smoothstep(0,2*sigma,rad));
}
float3 webcamSample(uint2 id, float progress) {
    float2 pointPx=id+0.5;
    float4 box=lerp(frame,crop,progress);
    float2 centerPx=(box.xy+box.zw)*0.5;
    float2 ext=box.zw-box.xy;
    float2 rel=pointPx-centerPx;
    float rad=lerp(pose.x,pose.y,progress);
    float alpha=lerp(pose.z,pose.w,progress);
    float floating=lerp(shadow.x,shadow.y,progress);
    float d=webcamDistance(rel,0.5*ext,rad);
    float coverage=saturate(0.5-d)*alpha;
    float4 samplePx=0;
    if(coverage>0) {
        float scaleFit=max(ext.x/canvas.z,ext.y/canvas.w);
        float2 sampleOffset=rel;
        if(phase.x!=0)sampleOffset.x=-sampleOffset.x;
        samplePx=bilinear(live,0.5*canvas.zw+sampleOffset/scaleFit,canvas.zw);
    }
    float3 screen=0;
    if(coverage<1 || (floating>0 && samplePx.a<255)) {
        float4 desktop=lerp(maskWindow,light,progress);
        if(desktop.w<=0) screen=source[id].rgb;
        else {
            // Fit only the desktop. Use output-space background pixels
            // outside its image, including at the tips of a moving split.
            float2 coords=(pointPx-desktop.xy)/desktop.z;
            if(any(coords<0) || any(coords>=canvas.xy))
                screen=splitBackground(pointPx,edgeAlpha);
            else
                screen=bilinear(source,coords,canvas.xy).rgb;
        }
        if(floating>0 && shadow.z>0)
            screen*=1-shadow.z*floating*alpha*webcamShadow(rel,ext,rad);
    }
    if(coverage<=0) return screen;
    samplePx.rgb+=screen*floating*(1-samplePx.a/255);
    float stroke=saturate(d+shadow.w+0.5)*floating*border.a/255;
    float3 color=lerp(samplePx.rgb,border.rgb,stroke);
    return lerp(screen,color,coverage);
}

[numthreads(16,16,1)]
void cameraPass(uint3 id:SV_DispatchThreadID) {
    if(any(id.xy>=(uint2)canvas.xy))return;
    float3 rgb=0;
    [loop] for(uint n=0;n<phase.y;n++) {
        rgb+=webcamSample(id.xy,(n+0.5)/phase.y);
    }
    target[id.xy]=uint4(round(clamp(rgb/phase.y,0,255)),255);
}
