// 3種類とも他の軌跡と同じ区間ごとの描画範囲を使う。
// 画面座標で評価し、画面をまたいでも波の位相や金属の反射を一致させる。

#if RIBBON_KIND == 5
// 水面の傾きは符号付きで足す。異なる通過の波が重なる場所では
// 山と山は強まり、山と谷は打ち消し合う。
float3 ripple(float d, float2 normal, float age, float amplitude) {
    float width=max(.94,knots[0].w*.165);
    float x=d/width;
    float crest=exp2(-x*x)+.22*exp2(-.13*x*x);
    float trough=exp2(-.33*(x+2.5)*(x+2.5));
    float trail=exp2(-.74*(x+5.6)*(x+5.6));
    float a=amplitude*(1-smoothstep(.26,1,age));
    float slope=(crest-.61*trough+.47*trail)*a;
    return float3(normal*slope,slope);
}
#elif RIBBON_KIND == 6
// 球と球の間のくびれを滑らかにつなぐ。高さと法線を同時に合成する。
float4 joinMetal(float4 surface, float2 delta, float radius) {
    float depth=radius*radius-dot(delta,delta);
    float softness=max(.1,.43*min(radius*radius,surface.w));
    float h=saturate(.5+.5*(depth-surface.z)/softness);
    // 遠い初期値からの線形補間で高さが丸め落ちるのを避ける。
    float blend=min(h,1-h);
    float z=max(surface.z,depth)+softness*blend*blend;
    return float4(lerp(surface.xy,delta,h),z,lerp(surface.w,radius*radius,h));
}

float4 mirror(float4 surface) {
    float radius=sqrt(max(surface.w,.001));
    float d=surface.z/(2.*radius);
    float alpha=smoothstep(-.54,.54,d)*smoothstep(.15,1.25,radius)*opacity;
    float3 n=normalize(float3(surface.xy,sqrt(max(.001,surface.z))));
    float3 r=reflect(float3(0,0,-1),n);
    float sky=-r.y+.23*r.x;
    float horizon=smoothstep(-.08,.12,sky);
    float3 silver=lerp(blue*.65,ice,horizon);
    silver*=.58+.42*(1-abs(sky));
    float strip=exp2(-72*(sky-.27)*(sky-.27));
    float rim=pow(1-saturate(n.z),2);
    float floorLight=exp2(-43*(sky+.71)*(sky+.71));
    float spec=pow(saturate(dot(r,normalize(float3(-.56,-.57,.61)))),18);
    float3 color=lerp(silver,hot,.78*strip)+ice*floorLight*.55;
    color=lerp(color,1,saturate(spec*1.3+rim*.94));
    return float4(saturate(color)*alpha,alpha);
}
#endif

float4 materialPS(float2 p, uint group, uint mask) {
#if RIBBON_KIND == 5
    float3 wave=0;
    float best=1e9, prev=1e9, age=0, force=0;
    float2 normal=0;
    uint last=0;
    float margin=knots[0].w;
    const float period=6.2831853/(4.8*19);
#elif RIBBON_KIND == 6
    float4 metal=float4(0,0,-1e12,1);
#else
    float4 light=0;
#endif
    [loop] while (mask!=0) {
        uint candidate=firstbitlow(mask);
        mask&=mask-1;
        float4 b=bounds[candidate];
        [branch] if (all(p>=b.xy) && all(p<=b.zw)) {
            if (candidate<group) return 0;
            uint first=candidate*GROUP_SIZE;
            float4 a=knots[first];
            [loop] for(uint i=first+1;i<=min(first+GROUP_SIZE,(uint)segments);++i) {
                float4 e=knots[i];
                float2 v=e.xy-a.xy;
                float l2=max(dot(v,v),1e-6);
                float t=saturate(dot(p-a.xy,v)/l2);
                float4 q=lerp(a,e,t);
                float2 delta=p-q.xy;
                float d2=dot(delta,delta);
#if RIBBON_KIND == 5
                float dt=(e.z-a.z)*curtain.y;
                float speed=sqrt(l2)/max(.00001,dt*scale);
                // 低速では一定時間ごとに小さな波紋が生まれ、発生地点から広がる。
                float left=frac((curtain.z/4.8-a.z*curtain.y)/period)*period;
                if(left<dt) {
                    float4 source=lerp(a,e,left/dt);
                    float2 d=p-source.xy;
                    float len=length(d);
                    float2 radial=d/max(len,.001);
                    // 弧を横切る細いさざ波は、速く進むほど後方だけに残る。
                    float rear=smoothstep(.07,.85,dot(radial,v*rsqrt(l2)));
                    float echo=lerp(1,.35*rear,smoothstep(140,550,speed));
                    wave+=ripple(len-(source.w-margin),radial,source.z,smoothstep(4,78,speed)*echo);
                }
                // 高速では引き波を連続的に描く。交差前後は別々の波として足す。
                // 通過点での垂線から波の伝播分だけさかのぼり、円の包絡線を求める。
                float along=dot(p-a.xy,v)/l2;
                float radiusChange=e.w-a.w;
                float perpendicular=length(p-a.xy-v*along);
                t=saturate(along+radiusChange*perpendicular*rsqrt(max(.0001,l2*(l2-radiusChange*radiusChange))));
                q=lerp(a,e,t);
                delta=p-q.xy;
                float len=length(delta);
                float dist=len-(q.w-margin);
                if(i>last+1 || (prev>best+.005 && dist<prev-.005)) {
                    if(force>0) wave+=ripple(best,normal,age,force);
                    best=1e9;
                    force=0;
                }
                last=i;
                prev=dist;
                if(dist<best) {
                    best=dist;
                    normal=delta/max(.001,len);
                    age=q.z;
                    force=smoothstep(145,540,speed);
                }
#elif RIBBON_KIND == 6
                float radius=e.w*.62;
                if(i==1) metal=joinMetal(metal,p-a.xy,a.w*.62);
                metal=joinMetal(metal,p-e.xy,radius);
                // 速く引くと細い首が先に切れ、丸い滴は残る。
                float pull=length(v)/max(1.,a.w+e.w);
                float neck=(1-smoothstep(.23,.88,pull)*smoothstep(.045,.29,q.z));
                float bridge=q.w*.66*neck;
                if(bridge>.2 && d2<q.w*q.w) metal=joinMetal(metal,delta,bridge);
#else
                float dist=sqrt(d2);
                float radius=max(.01,q.w);
                float power=saturate(radius/(scale*3.1))*(1-smoothstep(.49,1,q.z));
                float core=1-smoothstep(.034*radius,.069*radius+.93,dist);
                float glow=exp2(-4.6*d2/(radius*radius))*(1-smoothstep(.66,1,dist/radius));
                float corona=exp2(-55*d2/(radius*radius));
                float alpha=saturate(.55*glow+.64*corona+.97*core)*power;
                float3 color=lerp(blue,ice,corona);
                color=lerp(color,lerp(hot,1,.67),core);
                light=max(light,float4(color*alpha,alpha));
#endif
                a=e;
            }
        }
    }
#if RIBBON_KIND == 5
    if(force>0) wave+=ripple(best,normal,age,force);
    float gleam=dot(wave.xy,float2(-.51,-.86));
    float strength=.65*abs(wave.z)+.35*length(wave.xy);
    float alpha=saturate(strength*(.88+.22*charge)+.22*abs(gleam))*opacity;
    float3 color=lerp(blue,ice,smoothstep(-.42,.78,wave.z));
    color=lerp(color,hot,saturate(.75*gleam+.31*strength));
    return float4(color*alpha,alpha);
#elif RIBBON_KIND == 6
    return mirror(metal);
#else
    return light*opacity;
#endif
}
