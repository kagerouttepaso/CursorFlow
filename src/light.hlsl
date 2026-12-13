cbuffer Frame : register(b0) {
    float2 origin, inverseSize;
    float2 viewportOffset;
    float scale, energy;
    float dim, presetIndex, charge, detail;
    float3 ice; float opacity;
    float3 blue; float segments;
    float3 hot; float padding;
    float4 box;
    float4 knots[MAX_SEGMENTS + 1];
    float4 bounds[MAX_SEGMENTS / GROUP_SIZE];
};

// 帯を区間群ごとの矩形で描き、大円の内側や斜め移動時の広い空白を除外する。
float4 ribbonVS(uint id : SV_VertexID, out nointerpolation uint group : TEXCOORD0,
                out nointerpolation uint mask : TEXCOORD1,
                out float2 clipDistance : SV_ClipDistance) : SV_Position {
    group = id / 6;
    id %= 6;
    uint corner = id - (id >= 3 ? 1 : 0);
    if (id == 4) corner = 1;
    if (id == 5) corner = 3;
    // 帯の法線に各節の発光半径を投影し、斜め移動で矩形の隅に残る空白を切る。
    // 中心と半径は線形補間。節の両端を覆えば、その間の光も全て収まる。
    uint first = group * GROUP_SIZE;
    float2 tangent = knots[min(first+GROUP_SIZE,(uint)segments)].xy - knots[first].xy;
    float2 normal = float2(-tangent.y,tangent.x)*rsqrt(max(dot(tangent,tangent),1e-6));
    float2 interval = -1e30;
    [unroll] for (uint k = 0; k <= GROUP_SIZE; ++k) {
        float4 pt = knots[min(first+k,(uint)segments)];
        interval = max(interval,dot(pt.xy,normal)*float2(-1,1) + pt.w + 1);
    }
    float4 b = bounds[group];
    mask = 0;
    [loop] for (uint i = 0; i * GROUP_SIZE < (uint)segments; ++i) {
        float4 other = bounds[i];
        if (all(b.xy <= other.zw) && all(b.zw >= other.xy)) {
            mask |= 1u << i;
            // 最初の矩形が後続の光も描くので、後続との重なりは必ず残す。
            if (i > group) {
                float2 lo = max(b.xy,other.xy), hi = min(b.zw,other.zw);
                float2 mid = (lo+hi)*.5;
                float halfWidth = .5*dot(hi-lo,abs(normal));
                interval = max(interval,dot(mid,normal)*float2(-1,1) + halfWidth + 1);
            }
        }
    }
    float2 lo = max(floor(b.xy - origin),box.xy);
    float2 hi = max(lo,min(ceil(b.zw - origin),box.zw));
    float2 xy = lerp(lo,hi,float2(corner & 1,corner >> 1));
    clipDistance = interval - dot(xy + origin,normal)*float2(-1,1);
    xy *= inverseSize;
    return float4(xy * float2(2,-2) + float2(-1,1),0,1);
}

// 粒は発生した時刻と速度を持ち、帯の外へ出た後も個別に描く。
struct Spark {
    float2 center;
    float radius, alpha;
    float2 axis;
    float stretch, glint;
};
cbuffer Particles : register(b1) {
    Spark sparks[MAX_SPARKS];
};

struct SparkVertex {
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
    nointerpolation float3 light : TEXCOORD1;
};

SparkVertex sparkVS(uint vertex : SV_VertexID, uint instance : SV_InstanceID) {
    Spark s = sparks[instance];
    uint corner = vertex < 3 ? vertex : 5-vertex;
    if (vertex==5) corner=3;
    float2 uv = 2*float2(corner&1,corner>>1)-1;
    float2 across = float2(-s.axis.y,s.axis.x);
    float2 p = s.center-origin + s.radius*(s.axis*(uv.x*s.stretch)+across*uv.y);
    SparkVertex v;
    v.position=float4(p*inverseSize*float2(2,-2)+float2(-1,1),0,1);
    v.uv=uv;
    v.light=float3(s.alpha,s.glint,s.radius);
    return v;
}

float4 sparkPS(SparkVertex v) : SV_Target {
    [branch] if (presetIndex == 2) {
        // 通過点から上へ、緑の裾、青い薄膜、紫の光芒の順でほどける。
        float h = .5+.5*v.uv.x;
        float x = v.uv.y;
        float fold = v.light.y;
        float haze = exp2(-5*x*x)*(1-smoothstep(.62,1,abs(x)));
        float ray = exp2(-90*x*x);
        float veil = (.48*haze+.60*ray)*smoothstep(0,.055,h)*(1-smoothstep(.08,1,h));
        float3 tint = lerp(ice,blue,smoothstep(.02,.8,h+.27*(1-fold)));
        tint = lerp(tint,hot,.30*ray*(1-h));
        float a = veil*v.light.x;
        return float4(tint*a,a);
    }
    [branch] if (presetIndex == 4) {
        float2 uv = v.uv;
        float soak = v.light.y;
        float r = length(uv) + soak*.055*sin(11*uv.x+4*uv.y)*sin(7*uv.y-3*uv.x);
        float aa = min(.44,.55/v.light.z);
        float pigment = 1-smoothstep(.65-aa,.65+aa,r);
        float stain = (1-smoothstep(.40,1,r))*soak;
        float a = saturate(pigment*(1-.58*soak)+.54*stain)*v.light.x;
        float3 tint = lerp(ice,blue,.70*smoothstep(.22,.68,r));
        return float4(tint*a,a);
    }
    // 芯の輪郭は約1画素でなじませ、小さな粒にも明暗差を残す。
    float glint=v.light.y, radius=v.light.z;
    float r=length(v.uv);
    float coreRadius=max(.70,.14*radius);
    float edge=r*radius-coreRadius;
    float pin=1-smoothstep(-.50,.55,edge);
    float fringe=1-smoothstep(.0,.95,edge);
    // 瞬いたときだけ、進行軸とその直交方向に細い光条を伸ばす。
    float crossDistance=min(abs(v.uv.x),abs(v.uv.y))*radius;
    float rays=(1-smoothstep(.06,.92,crossDistance))*(1-smoothstep(.08,.96,r));
    float alpha=saturate(.52*fringe+.68*pin+.08*exp2(-12*r*r)+1.25*glint*rays)*v.light.x;
    float3 tint=lerp(lerp(blue,ice,.48),lerp(hot,1,.86*glint),saturate(pin+glint*rays));
    return float4(tint*alpha,alpha);
}

// 定数にして他のプリセットの分岐や、Flow では不要な交差判定をコンパイル時に除く。
#ifndef RIBBON_KIND
#define RIBBON_KIND 0
#endif
static const uint kind = RIBBON_KIND;

float4 shadeTrail(float best, float u, float across, float widthPx, uint segment) {
    float r2 = saturate(1-best);
    float glow = exp2((-6.7+3.6*energy)*r2)*smoothstep(0,0.4,best);
    float core = 1-smoothstep(0.006,0.065,r2);
    float body = exp2(-26*r2)*best;
    float a = saturate(glow*(0.32+0.24*charge) + body*0.46 + core*0.22);
    float3 bright = lerp(ice,hot,charge*charge);
    float3 rgb = lerp(blue,bright,saturate(core*0.65+body*0.35+charge*glow*0.22));
    float shape = kind==2 ? smoothstep(0,.08,u) : 1;
    float focus = 1-shape*detail;
    [branch] if (kind > 0 && best>0 && focus<1) {
        float peakAlpha = a;
        float3 peakColor = rgb;
        float d = across;
        float taper = 1-smoothstep(.48,1,u);
        if (kind == 1) {
            // 3本の中心線は独立に動く。糸の芯を1画素程度まで保つ。
            float w = max(.12,.83/max(widthPx,.01));
            float thread = exp2(-r2/(w*w))*min(1,.17/w);
            uint strand = segment / (MAX_SEGMENTS / 3);
            float sheen = strand==1 ? .96 : (strand==0 ? .32 : .08);
            float3 silk = strand==2 ? lerp(blue,bright,.51) : bright;
            a = saturate(.36*glow+.18*body+.90*thread)*taper*smoothstep(0,.16,best);
            rgb = lerp(blue,silk,saturate(.15+body+.36*thread));
            rgb = lerp(rgb,hot,sheen*thread);
        } else if (kind == 2) {
            // Aurora：幕の根元に明るい稜線を残す。
            float ridge = exp2(-62*r2);
            a = saturate(.42*glow+.28*body+.52*ridge)*taper;
            rgb = lerp(blue,ice,saturate(.52+.48*body-.64*u));
            rgb = lerp(rgb,hot,(.48+.30*energy)*ridge);
        } else if (kind == 3) {
            // Comet：熱い芯から細く引く尾と、周囲に散った星。
            float fire = exp2((-92+40*energy)*r2);
            float head = energy*exp2(-19*r2-200*u*u);
            a = saturate(.33*glow+.91*fire+.56*head);
            rgb = lerp(blue,bright,saturate(.3+body));
            rgb = lerp(rgb,hot,fire);
        } else {
            // Ink：筆圧のような太さの変化と、かすれを残す輪郭。
            float width = .22+.54*smoothstep(.0,.16,u)-.17*smoothstep(.38,.83,u)+energy*(.10-.09*u);
            float border = sqrt(r2)-width;
            float aa = max(.05,.68/max(widthPx,0.01));
            float ink = 1-smoothstep(-aa,aa,border);
            float brush = max(.075, .68/max(widthPx,.01));
            float glint = exp2(-pow(abs(d+.58*width)/brush,2))*.075/brush;
            a = (1-smoothstep(.06-aa,.06+aa,border))*taper;
            // 筆圧が増すと穂先が分かれ、地色が細くのぞく。
            float bristle = exp2(-pow(abs(d-.67*width)/brush,2))*.075/brush;
            a *= 1-(.65+.22*energy)*bristle*smoothstep(.03,.20,u);
            rgb = lerp(blue,lerp(ice,hot,.28*charge),ink*(.74+.26*saturate(.5-d)));
            rgb = lerp(rgb,hot,.64*glint);
        }
        // ごく短い帯だけ糸や筆の模様を抑える。強く振っても固有の形を保つ。
        a = lerp(a,peakAlpha,focus);
        rgb = lerp(rgb,peakColor,focus);
    }
    a *= opacity;
    return float4(rgb*a,a);
}

float4 ribbonPS(float4 pos : SV_Position, nointerpolation uint group : TEXCOORD0,
                nointerpolation uint mask : TEXCOORD1) : SV_Target {
    float2 p = pos.xy + origin + viewportOffset;
    float4 own = bounds[group];
    if (any(p < own.xy) || any(p > own.zw)) discard;
    float best = 0, u = 0, across = 0, widthPx=0;
    float4 layers = 0;
    float last = 0;
    uint previous = 0, segment = 0;
    // 濃度だけで色が決まる Flow 以外は、装飾のある区間ごとに交差を分ける。
    bool layered = kind > 0 && detail > 0;
    [loop] while (mask != 0) {
        uint candidate = firstbitlow(mask);
        mask &= mask - 1;
        float4 b = bounds[candidate];
        [branch] if (all(p >= b.xy) && all(p <= b.zw)) {
            // 画素を含む最初の矩形だけが全候補を評価し、交差部分の二重合成を防ぐ。
            [branch] if (candidate < group) return 0;
            uint start = candidate * GROUP_SIZE;
            float4 a = knots[start];
            [loop] for (uint i = start+1; i <= min(start+GROUP_SIZE,(uint)segments); ++i) {
                float4 end = knots[i];
                float2 v = end.xy-a.xy;
                float t = saturate(dot(p-a.xy,v)/max(dot(v,v),1e-6));
                float4 q = lerp(a,end,t);
                float2 offset = p-q.xy;
                // プリセット別に最適化しても距離の積和の順番を保ち、丸めの差を防ぐ。
                float r2 = mad(offset.x,offset.x,offset.y*offset.y)/(q.w*q.w);
                // 正規化距離の二乗に末尾の減衰を含め、勝つ線分が変わる所でも輝度を連続にする。
                float u2 = q.z*q.z;
                float fade = u2*u2*u2 * (0.35 + 0.65*u2*u2);
                float score = (1-r2)*(1-fade);
                // 区間を先端から順にたどり、いったん遠ざかってまた近づいたら別の通過とみなす。
                // 最寄りの線だけで装飾を決めると、隣の糸や筆の縁を途中で切ってしまう。
                [branch] if (layered && best > 0 && score > 0 &&
                    (i > previous+1 || (last < best-1e-5 && score > last+1e-5))) {
                    layers = max(layers,shadeTrail(best,u,across,widthPx,segment));
                    best = 0;
                }
                last = score;
                if (score > 0) previous = i;
                if (score > best) {
                    best = score;
                    segment = i-1;
                    u = q.z;
                    widthPx = q.w;
                    across = (v.x*offset.y-v.y*offset.x)*rsqrt(max(dot(v,v),1e-6))/q.w;
                }
                a = end;
            }
        }
    }
    [branch] if (best <= 0) return 0;
    // 乗算済みの各成分の最大値を一度だけ合成し、重なった分の白飛びを防ぐ。
    return max(layers,shadeTrail(best,u,across,widthPx,segment));
}

float4 screenVS(uint id : SV_VertexID) : SV_Position {
    return float4(id == 1 ? 3 : -1, id == 2 ? -3 : 1, 0, 1);
}

// ClearView がない環境で変更領域を透明に戻す。
float4 screenPS(float4 pos : SV_Position) : SV_Target { return 0; }
