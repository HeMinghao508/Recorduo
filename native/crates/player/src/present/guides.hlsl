// Paused Viewfinder only. Positions, strokes and handles are in display DIPs
// regardless of the current preview resolution and monitor scale.
cbuffer Guides : register(b0) {
    float2 dip;
    float markKind;
    float dark;
    float4 lens;
    float4 safe;
    float4 mark;
};
static const float pi=3.14159265359;
void over(inout float4 c, float3 rgb, float alpha) {
    c=c*(1-alpha)+float4(rgb,255)*(alpha/255);
}
float mask(float d) { return saturate(.5-d/max(.0001,fwidth(d))); }
float stroke(float d,float width) { return mask(abs(d)-width*.5); }
float box(float2 p,float4 rect,float r) {
    float2 b=(rect.zw-rect.xy)*.5;
    r=min(r,min(b.x,b.y));
    float2 q=abs(p-rect.xy-b)-b+r;
    return length(max(q,0))+min(max(q.x,q.y),0)-r;
}
float dashed(float t) {
    float u=frac((t+2)/9)*9;
    return saturate(.5+min(u-2,7-u));
}
// Continuous path length from the first point on the top edge.
float perimeter(float2 p,float4 rect,float r) {
    float2 b=(rect.zw-rect.xy)*.5;
    r=min(r,min(b.x,b.y));
    float2 a=b-r;
    float2 v=p-rect.xy-b;
    float2 q=abs(v)-a;
    float corner=pi*r*.5;
    float x=2*a.x+corner,y=2*a.y+corner;
    if(q.x<=0||q.y<=0) {
        if(q.y>=q.x) return v.y<0 ? a.x+v.x : x+y+a.x-v.x;
        return v.x>0 ? x+a.y+v.y : x+y+x+a.y-v.y;
    }
    float arc=r*atan2(q.y,q.x);
    if(v.y<0) return v.x>=0 ? x-arc : x+y+x+y-corner+arc;
    return v.x>=0 ? x+y-corner+arc : x+x+y-arc;
}
float4 guides(float4 position:SV_POSITION):SV_Target {
    float2 p=position.xy*dip;
    float4 c=0;
    if(lens.z>lens.x) {
        float d=box(p,lens,5);
        over(c,float3(6,9,17),mask(-d)*138/255);
        over(c,0,stroke(d,4)*131/255);
        over(c,float3(88,157,255),stroke(d,2));
        float mid=length(p-(lens.xy+lens.zw)*.5);
        over(c,float3(15,21,36),mask(mid-6)*153/255);
        over(c,255,max(stroke(mid-6,1),mask(mid-2)));
    }
    if(safe.z>safe.x) {
        float d=box(p,safe,8);
        over(c,0,stroke(d,2)*89/255);
        over(c,float3(114,168,255),mask(d)*13/255);
        over(c,255,stroke(d,1)*dashed(perimeter(p,safe,8))*235/255);
    }
    if(markKind>0) {
        float2 halfSize=(mark.zw-mark.xy)*.5;
        float2 v=p-mark.xy-halfSize;
        float2 q=abs(v)-halfSize;
        float node=length(q);
        if(markKind==2) {
            node=min(length(p-mark.xy),length(p-mark.zw));
        } else {
            if(halfSize.x>=16) node=min(node,length(float2(v.x,q.y)));
            if(halfSize.y>=16) node=min(node,length(float2(q.x,v.y)));
            if(markKind==1) {
                float d=box(p,mark,4);
                over(c,0,stroke(d,1.8)*102/255);
                over(c,255,stroke(d,1)*dashed(perimeter(p,mark,4))*235/255);
            }
            if(markKind==3) {
                float2 unit=v/max(halfSize,.000001);
                float radius=(halfSize.x+halfSize.y)*.5;
                float d=(length(unit)-1)*radius;
                float angle=atan2(unit.y,unit.x);
                over(c,255,stroke(d,1)*dashed((angle<0?angle+2*pi:angle)*radius)*235/255);
            }
        }
        over(c,255,mask(node-3.75));
        over(c,dark>0?float3(19,92,190):float3(18,103,213),stroke(node-3.75,1.5));
    }
    return c;
}
