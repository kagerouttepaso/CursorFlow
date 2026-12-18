// Wake は左右の波頭、Mercury は液柱、Arc は発生地点に残る放電路を描く。
// RGB は乗算済み。画面境界でも同じデスクトップ座標から評価する。

#if RIBBON_KIND == 6
// 線分に沿って半径が変わる液柱。各画素で高さの二乗 r(t)^2-|p-c(t)|^2
// が最大になる t を解析的に求め、球を等間隔に並べた凹凸を作らない。
float4 column(float2 p,float4 a,float4 b) {
    float2 v=b.xy-a.xy;
    float ra=max(0,(a.w-1)/1.28), rb=max(0,(b.w-1)/1.28);
    float dr=rb-ra;
    float denom=dot(v,v)-dr*dr;
    float t=denom>.00001 ? saturate((dot(p-a.xy,v)+ra*dr)/denom) : (rb>ra ? 1 : 0);
    float2 d=p-lerp(a.xy,b.xy,t);
    float r=lerp(ra,rb,t);
    return float4(d,r*r-dot(d,d),r);
}

float4 mirror(float4 surface) {
    float r=max(.01,surface.w);
    float d=surface.z/(2.*r);
    float alpha=smoothstep(-.54,.54,d)*smoothstep(.15,1.12,r);
    float3 n=normalize(float3(surface.xy,sqrt(max(.001,surface.z))));
    float3 reflected=reflect(float3(0,0,-1),n);
    float sky=-reflected.y+.23*reflected.x;
    float horizon=smoothstep(-.08,.12,sky);
    float3 silver=lerp(blue*.65,ice,horizon);
    silver*=.58+.42*(1-abs(sky));
    float strip=exp2(-72*(sky-.27)*(sky-.27));
    float rim=pow(1-saturate(n.z),2);
    float floorLight=exp2(-43*(sky+.71)*(sky+.71));
    float spec=pow(saturate(dot(reflected,normalize(float3(-.56,-.57,.61)))),18);
    float3 color=lerp(silver,hot,.78*strip)+ice*floorLight*.55;
    color=lerp(color,1,saturate(spec*1.3+rim*.94));
    return float4(saturate(color)*alpha,alpha);
}
#endif

float4 materialPS(float2 p, uint group, uint mask) {
    // 重なる画素は最初の矩形だけが描く。後続の矩形では発光計算に入らない。
    [loop] while(firstbitlow(mask)<group) {
        float4 b=bounds[firstbitlow(mask)];
        if(all(p>=b.xy) && all(p<=b.zw)) return 0;
        mask&=mask-1;
    }
    float fromTip=length(p-pointer.xy)/scale;
#if RIBBON_KIND == 7
    float tip=smoothstep(330,960,pointer.z);
    float drive=max(max(smoothstep(245,920,pointer.z),charge),smoothstep(340,1350,pointer.w));
    float clear=lerp(smoothstep(13,36,fromTip),1,tip);
#else
    // 中低速では余白を固定し、直近の速さで尾全体を明滅させない。
    float gap=1-smoothstep(825,1575,pointer.z);
    float clear=smoothstep(17*gap-4,25*gap+0.01,fromTip);
#endif
    if(clear<=0) return 0;
    float4 light=0;
#if RIBBON_KIND == 5
    float margin=knots[0].w;
    float crest=0, arcs=0, foam=0, rings=0;
    // その画素を通る波の強さ、経過時間、波頭からの距離。
    float3 earlier=0, interference=0;
#elif RIBBON_KIND == 6
    float4 metal=float4(0,0,-1e12,0);
#endif
    [loop] while (mask!=0) {
        uint candidate=firstbitlow(mask);
        mask&=mask-1;
        float4 b=bounds[candidate];
        [branch] if (all(p>=b.xy) && all(p<=b.zw)) {
            uint first=candidate*GROUP_SIZE;
            float4 a=knots[first];
#if RIBBON_KIND == 6
            // 銀滴は液柱の末尾にまとめてある。液柱だけの区間群では
            // 途中で粒の種類や終端を調べず、混在する末尾だけを個別に処理する。
            [branch] if(first+GROUP_SIZE <= (uint)segments && knots[first+GROUP_SIZE].z>=0) {
                [unroll] for(uint j=1;j<=(uint)GROUP_SIZE;++j) {
                    float4 e=knots[first+j];
                    float4 s=column(p,a,e);
                    if(s.z>metal.z) metal=s;
                    a=e;
                }
                continue;
            }
            [loop]
#else
            [unroll]
#endif
            for(uint k=1;k<=(uint)GROUP_SIZE;++k) {
                uint i=first+k;
                if(i>(uint)segments) break;
                float4 e=knots[i];
                [branch] if(e.z<0) {
#if RIBBON_KIND == 5
                    float2 pos=p-e.xy;
                    float radius=max(.01,e.w);
                    float d=length(pos);
                    if(e.z < -2.) {
                        // 輪は中を塗らず、文字を狙う手元側にだけ広く余白を取る。
                        float x=(d-radius+margin)/max(.66,.74*scale);
                        float rim=exp2(-x*x)+.09*exp2(-.19*x*x);
                        // 水面の反射を円周の一部に集め、輪全体が文字を覆うのを防ぐ。
                        float sheen=dot(pos/max(d,.01),float2(-.6,-.8));
                        float reflection=.59+.41*smoothstep(-.35,.97,sheen);
                        rings=max(rings,(-2.-e.z)*rim*reflection*smoothstep(15,34,fromTip));
                    } else {
                        foam=max(foam,(1-smoothstep(.24*radius,.63*radius,d))*smoothstep(.1,2.,radius));
                    }
#elif RIBBON_KIND == 6
                    float2 d=p-e.xy;
                    float r=e.w*.78;
                    float depth=r*r-dot(d,d);
                    if(depth>metal.z) metal=float4(d,depth,r);
#endif
                    a=e;
                    continue;
                }
#if RIBBON_KIND == 6
                float4 s=column(p,a,e);
                if(s.z>metal.z) metal=s;
#elif RIBBON_KIND == 5
                // 中心と半径が線形に動く円の族。距離 |p-c(t)|-r(t) が
                // 最小になる t で、円周とその共通接線が一致する。
                float2 v=e.xy-a.xy, rel=p-a.xy;
                float l2=dot(v,v);
                [branch] if(l2<1e-5) { a=e; continue; }
                float dr=e.w-a.w;
                // 伝播のほうが速い区間では、通過点に残した円だけを描く。
                float wake=1-smoothstep(.38,.82,dr*rsqrt(l2));
                [branch] if(wake<=0) { a=e; continue; }
                float crossDist=abs(v.x*rel.y-v.y*rel.x);
                float t=saturate((dot(rel,v)+dr*crossDist*rsqrt(max(1e-6,l2-dr*dr)))/l2);
                float4 q=lerp(a,e,t);
                float2 delta=p-q.xy;
                float d=length(delta);
                float r=q.w-margin;
                // 外側は干渉も消え、内側の波としぶきの exp2 も 0 になる距離。
                [branch] if(d-r>2*margin) { a=e; continue; }
                float expansion=dr/max(.0001,(e.z-a.z)*curtain.y*scale);
                float opening=smoothstep(14,92,expansion);
                float band=lerp(.76*scale,.174*margin,smoothstep(.5,5,r/scale)*opening);
                float x=(d-r)/band;
                float fade=(1-smoothstep(.20,.97,q.z))*wake;
                // 接線の近傍ほど隣の円と重なって明るくなる。端では同じ
                // 円周を内側へ回り込ませ、独立した閉じた輪を作らない。
                float2 radial=delta/max(d,.01);
                float slope=abs(dot(radial,v)+dr)*rsqrt(l2);
                // 曲がり角の外側では前後の接点の間も同じ円弧が波頭になる。
                // 隣の区間に入って距離が再び増す場合は円弧全体を残す。
                [flatten] if(t>=1 && i<(uint)segments) {
                    float4 following=knots[i+1];
                    float2 next=following.xy-e.xy;
                    float next2=dot(next,next);
                    [flatten] if(following.z>=0 && next2>1e-5) {
                        float turn=(dot(radial,next)+following.w-e.w)*rsqrt(next2);
                        slope=min(slope,max(0,turn));
                    }
                }
                if(i==1 && t==0) slope=0;
                float tangent=exp2(-27*slope*slope);
                // 外側のにじみを描画範囲の手前で消し切る。
                float rim=(exp2(-x*x)+.21*exp2(-.13*x*x))*(1-smoothstep(.43,.74,(d-r)/margin));
                float inside=exp2(-1.3*(x+3.1)*(x+3.1))*smoothstep(3,13,r/scale);
                crest=max(crest,fade*tangent*(rim+.25*inside));
                float arc=exp2(-lerp(1.55,2.4,opening)*slope*slope)*rim;
                arcs=max(arcs,fade*arc);
                // 波頭からの距離の差が位相差になる。同じ波を近似する隣接区間を
                // 除き、別の通過時刻の波が重なるときだけ明暗の縞を作る。
                float flank=1-smoothstep(.35,.90,(d-r)/margin);
                float amplitude=exp2(-.025*x*x)*flank*tangent
                    *sqrt(fade)*smoothstep(1.5,7.,r/scale);
                float overlap=amplitude*earlier.x*smoothstep(.07,.21,q.z-earlier.y);
                if(overlap>interference.x)
                    interference=float3(overlap,x-earlier.z,x+earlier.z);
                if(amplitude>earlier.x) earlier=float3(amplitude,q.z,x);
                [branch] if(energy>0) {
                    float phase=curtain.z-4.8*q.z*curtain.y;
                    float spray=sin(51*phase+1.6*sin(13*phase));
                    float lace=exp2(-1.2*pow(abs(x+2.-1.2*spray),2));
                    foam=max(foam,fade*energy*lace*(.40+.25*spray)*tangent);
                }
#else
                float2 v=e.xy-a.xy;
                float t=saturate(dot(p-a.xy,v)/max(dot(v,v),1e-6));
                float4 q=lerp(a,e,t);
                float2 delta=p-q.xy;
                float d2=dot(delta,delta);
                float radius=max(.01,q.w);
                // 半径の2倍を超えるとコロナは exp2(-156) 以下。細い枝の芯には2px残す。
                [branch] if(d2>max(4.,4.*radius*radius)) { a=e; continue; }
                float dist=sqrt(d2);
                float power=abs(e.z)*saturate(radius/(scale*3.1));
                float core=1-smoothstep(.026*radius,.062*radius+.90,dist);
                float glow=exp2(-4.4*d2/(radius*radius))*(1-smoothstep(.65,1,dist/radius));
                float corona=exp2(-39*d2/(radius*radius));
                float alpha=saturate((.42*glow+.55*corona+1.13*core)*power);
                // 白い芯のすぐ外に色を集め、遠い光は薄く広げる。
                float3 color=lerp(blue,ice,corona*(1-.86*shadowReduction));
                alpha*=1-.48*shadowReduction*(1-corona)*(1-core);
                color=lerp(color,lerp(hot,1,.81),core);
                light=max(light,float4(color*alpha,alpha));
#endif
                a=e;
            }
        }
    }
    float strength=1;
#if RIBBON_KIND == 5
    // 波頭の周りのにじみは透かし、内側に並ぶ細い円弧には陰影を残す。
    strength=1-.56*smoothstep(.01,.16,arcs-crest);
    // 位相差に沿う筋に、山同士が出会う位置の短い輝きを重ねる。
    float contrast=interference.x*dot(cos(.76*interference.yz),float2(.75,.25));
    float lift=max(0,contrast), hollow=max(0,-contrast);
    float alpha=saturate((.38*crest+.62*arcs)*(1-.84*hollow)+.12*interference.x+.95*lift+foam);
    float3 color=lerp(blue,ice,smoothstep(.05,.85,crest+.61*arcs));
    color=lerp(color,hot,saturate(.50*crest+foam));
    color=lerp(color,blue,.70*hollow);
    color=lerp(color,lerp(ice,1,smoothstep(.04,.65,lift)),saturate(3.2*lift));
    light=float4(color*alpha,alpha);
    float glow=.62*rings;
    light=max(light,float4(lerp(ice,hot,saturate(rings*.55))*glow,glow));
#elif RIBBON_KIND == 6
    // mirror の輪郭の外では反射色を求める必要がない。
    [branch] if(metal.z < -1.1*metal.w) return 0;
    light=mirror(metal);
#else
    light*=.16+.84*drive;
#endif
    return translucent(light*(opacity*clear),strength);
}
