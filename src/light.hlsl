cbuffer Frame : register(b0) {
    float2 origin, inverseSize;
    float2 viewportOffset;
    float scale, energy;
    float dim, presetIndex, charge, detail;
    float3 ice; float opacity;
    float3 blue; float segments;
    float3 hot; float particleScale;
    float4 box;
    float4 knots[MAX_SEGMENTS + 1];
    float4 bounds[MAX_SEGMENTS / GROUP_SIZE];
    float4 curtain; // 最大高さ、軌跡の時間幅、揺れの位相、描画不要な区間群
    float4 pointer; // 操作点のデスクトップ座標、直近と軌跡全体の速度
    float shadowReduction;
};

// 帯を区間群ごとの矩形で描き、大円の内側や斜め移動時の広い空白を除外する。
float4 ribbonVS(uint id : SV_VertexID, out nointerpolation uint group : TEXCOORD0,
                out nointerpolation uint mask : TEXCOORD1,
                out float2 clipDistance : SV_ClipDistance) : SV_Position {
    group = id / 6;
    uint skip = (uint)curtain.w;
    if ((skip & (1u << group)) != 0) {
        mask = 0;
        clipDistance = -1;
        return 0;
    }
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
        if (!(skip & (1u << i)) && all(b.xy <= other.zw) && all(b.zw >= other.xy)) {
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

// 軌跡上の点と幕の上端を結ぶ。高速でも隣の区間と辺を共有し、
// 折り返しで丸めた軌跡と、幕の立ち上がる位置がずれない。
struct VeilPoint {
    float2 p;
    float3 uv;
};

VeilPoint veilPoint(uint i, uint row) {
    float top = float(row)/CURTAIN_ROWS;
    float4 k = knots[i];
    float4 ahead = knots[max(0, (int)i-5)];
    float4 behind = knots[min(i+5, (uint)segments)];
    float dt = max(.0001, (behind.z-ahead.z)*curtain.y);
    float2 velocity = (ahead.xy-behind.xy)/(dt*scale);
    float speed = length(velocity);
    float2 incoming = k.xy-behind.xy;
    float2 outgoing = ahead.xy-k.xy;
    float2 turn = incoming/(length(incoming)+4*scale)-outgoing/(length(outgoing)+4*scale);
    float force = smoothstep(90,1260,speed);
    float2 drift = velocity/(speed+1050);
    // 加速すると流れに引かれ、反転時は直前の進行方向に上端が残る。
    float lean = clamp(.84*drift.x + .42*drift.y + .52*turn.x + .16*turn.y,-.92,.92);
    float age = k.z*curtain.y;
    float wave = curtain.z-4.8*age;
    float fold = .81+.12*sin(5*wave)+.07*sin(11*wave+.8);
    float open = smoothstep(0,.20,k.z)*(1-smoothstep(.64,1,k.z));
    float height = curtain.x * open * fold * (.48+.52*force);
    float2 p = k.xy-origin+float2(lean*(.65+.35*top),-1)*height*top;
    VeilPoint v;
    v.p = p;
    // 幕を真横から見る折り目では、面の向きが反転する前に光を弱める。
    float face = abs(velocity.x + velocity.y*lean*(.65+.70*top)) / max(speed,1);
    v.uv = float3(k.z,top,force*smoothstep(.10,.54,face));
    return v;
}

// 高さと色は画面座標から直接求める。GPUの頂点補間に任せると、小さい
// 描画領域を移動した時や、折り目の細い三角形で端数が1階調ずれる。
struct VeilVertex {
    float4 position : SV_Position;
    nointerpolation float2 base : TEXCOORD0;
    nointerpolation float3 uv : TEXCOORD1;
    nointerpolation float3 dx : TEXCOORD2;
    nointerpolation float3 dy : TEXCOORD3;
};

VeilVertex surfaceTriangle(uint id, VeilPoint a, VeilPoint b, VeilPoint c) {
    float2 ab=b.p-a.p, ac=c.p-a.p;
    float det=ab.x*ac.y-ab.y*ac.x;
    float inv=abs(det)>.00001 ? 1./det : 0;
    VeilVertex v;
    float2 p = id%3==0 ? a.p : (id%3==1 ? b.p : c.p);
    v.position = float4(p*inverseSize*float2(2,-2)+float2(-1,1),0,1);
    v.base=a.p;
    v.uv=a.uv;
    v.dx=((b.uv-a.uv)*ac.y-(c.uv-a.uv)*ab.y)*inv;
    v.dy=((c.uv-a.uv)*ab.x-(b.uv-a.uv)*ac.x)*inv;
    return v;
}

VeilVertex curtainVS(uint id : SV_VertexID, uint row : SV_InstanceID) {
    uint i = id/6;
    bool second = (id%6)>=3;
    VeilPoint a = veilPoint(i+uint(second),row+uint(second));
    VeilPoint b = veilPoint(i+1,row);
    VeilPoint c = veilPoint(i,row+1);
    return surfaceTriangle(id,a,b,c);
}

// 中央の軌道だけが末端から先端の順に格納されている。
static const uint silkN = MAX_SEGMENTS/3;
VeilPoint silkPoint(uint i, uint rail) {
    uint j = rail==0 ? i : (rail==1 ? 2*silkN-i : 2*silkN+i);
    float4 k = knots[j];
    uint lo = max(0,(int)i-2), hi = min(i+2,silkN);
    float2 tangent = knots[2*silkN-lo].xy-knots[2*silkN-hi].xy;
    // 繊維に沿う方向が変わると反射する位置も変わる。
    float tilt = dot(tangent,float2(.74,-.67))/(length(tangent)+scale);
    VeilPoint v;
    v.p = k.xy-origin;
    v.uv = float3(k.z,rail*.5,tilt);
    return v;
}

VeilVertex silkVS(uint id : SV_VertexID, uint row : SV_InstanceID) {
    uint i=id/6, s=uint((id%6)>=3);
    return surfaceTriangle(id,silkPoint(i+s,row+s),silkPoint(i+1,row),silkPoint(i,row+1));
}

// 乗算済みRGBを保ち、白地で灰色の影になる分だけ背景を透かす。
// αはRGBの最大値を下回らせず、無彩色や暗い指定色、濃い芯の陰影は残す。
float4 translucent(float4 p, float strength = 1, float preserve = 1) {
    float peak = max(p.r,max(p.g,p.b));
    float chroma = peak-min(p.r,min(p.g,p.b));
    float shade = min(max(0,p.a-peak),1.5*chroma);
    float relief = preserve*smoothstep(.40,.88,p.a);
    p.a -= .92*strength*shade*(1-relief);
    // 淡い主色では色差が小さく、上の補正だけでは暗い縁が残る。
    // 白地での灰色成分 (α−peak) に色差で上限を設け、布の折り目や筆跡には陰影を残す。
    float excess = max(0,p.a-peak-(.18+.24*relief)*chroma);
    p.a -= shadowReduction*excess;
    return p;
}

float4 silkPS(VeilVertex v) : SV_Target {
    float2 d = v.position.xy+viewportOffset-v.base;
    float3 uv = v.uv+d.x*v.dx+d.y*v.dy;
    float u = saturate(uv.x), t = saturate(uv.y);
    float wave = curtain.z-4.8*curtain.y*u;
    float fold = .5+.25*uv.z+.24*sin(2*wave+8*u);
    float offset = t-fold;
    float luster = exp2(-24*offset*offset);
    float glint = exp2(-164*offset*offset);
    float grain = 1-smoothstep(.012,.036,abs(v.dx.y)+abs(v.dy.y));
    float fiber = grain*sin(t*78+u*2);
    float tone = saturate(.23+.63*luster+.16*uv.z+.028*fiber);
    float3 dye = lerp(blue,ice,tone);
    float3 silk = lerp(dye,hot,.46*luster+.47*glint);
    float alpha = (.39+.36*luster+.15*glint+.02*fiber+.08*charge);
    float2 span=abs(v.dx.xy)+abs(v.dy.xy);
    alpha *= 1-smoothstep(.18,.65,span.y);
    alpha *= smoothstep(.01,.12,u)*(1-smoothstep(.44,.93,u))*opacity;
    return translucent(float4(silk*alpha,alpha));
}

float4 curtainPS(VeilVertex v) : SV_Target {
    float2 d=v.position.xy+viewportOffset-v.base;
    float3 uv = saturate(v.uv+d.x*v.dx+d.y*v.dy);
    float u=uv.x, h=uv.y;
    float wave = curtain.z - u*curtain.y*4.8;
    float fold = .5 + .5*sin(12*wave+.84*sin(5*wave)+h*.85);
    float wisp = .5 + .5*sin(42*wave+2.7*sin(13*wave)+h*.6);
    float tint = smoothstep(.04,.74,h+.16*(1-fold));
    float3 base = lerp(ice,hot,.24*(1-h));
    float3 rgb = lerp(base,blue,tint);
    float veil = .50+.31*fold+.19*wisp;
    float a = veil*(1-smoothstep(.08,.85+.15*fold,h))*exp2(-1.04*h);
    a *= smoothstep(0,.08,u)*(1-smoothstep(.42,.98,u))*uv.z*opacity;
    // 折り返しで幅が1画素を切る三角形と、下端の段差をなじませる。
    float2 span = abs(v.dx.xy) + abs(v.dy.xy);
    a *= (1-smoothstep(.012,.054,span.x)) * smoothstep(0,max(.008,.75*span.y),h);
    return translucent(float4(rgb*a,a));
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
    s.radius *= particleScale;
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

float3 pigment(float strength = 1) {
    float high=max(ice.r,max(ice.g,ice.b));
    float low=min(ice.r,min(ice.g,ice.b));
    return lerp(blue,ice*ice,strength*.87*smoothstep(.18,.72,high-low));
}

float4 sparkPS(SparkVertex v) : SV_Target {
    [branch] if (presetIndex == 4) {
        float2 uv = v.uv;
        float soak = v.light.y;
        // 着地するまでは前が丸く、筆先へ細く糸を引く。
        uv.y *= 1 + (.45-.76*uv.x)*(1-soak);
        float r = length(uv) + soak*.026*sin(11*uv.x+4*uv.y)*sin(7*uv.y-3*uv.x);
        // 輪郭のアンチエイリアスだけを残す。外側へのにじみや光彩は付けない。
        float edge = (r-.73)*v.light.z;
        float a = (1-smoothstep(-.48,.48,edge))*v.light.x;
        float lip = smoothstep(-1.05,-.16,edge)*saturate(v.light.z-1.);
        float3 tint = lerp(ice,pigment(1-shadowReduction),.56*lip);
        float gleam = 1-smoothstep(.08,.21,length(uv+float2(.17,.29)));
        tint = lerp(tint,1,.88*gleam*saturate(v.light.z-2.));
        return translucent(float4(tint*a,a));
    }
    // 芯の輪郭は約1画素でなじませ、小さな粒にも明暗差を残す。
    float glint=v.light.y, radius=v.light.z;
    // 瞬きの時刻は変えず、振った勢いで光条を太くし、芯のまわりにも光を広げる。
    float flare = energy * glint;
    float r=length(v.uv);
    float coreRadius=max(.70,.14*radius);
    float edge=r*radius-coreRadius;
    float pin=1-smoothstep(-.50,.55,edge);
    float fringe=1-smoothstep(.0,.95,edge);
    // 瞬いたときだけ、進行軸とその直交方向に細い光条を伸ばす。
    float crossDistance=min(abs(v.uv.x),abs(v.uv.y))*radius;
    float rays=(1-smoothstep(.06,.92+1.15*flare,crossDistance))*(1-smoothstep(.08+.18*flare,.96,r));
    float halo=(.08+.32*flare)*exp2(-12*r*r);
    float flash=glint+.65*flare;
    float alpha=saturate(.62*fringe+.68*pin+halo+1.5*flash*rays)*v.light.x;
    float3 tint=lerp(pigment(),ice,.43);
    float shine=saturate(.78*pin+.52*glint*smoothstep(.60,1,rays));
    tint=lerp(tint,lerp(hot,1,.68*glint),shine);
    return translucent(float4(tint*alpha,alpha));
}

// 定数にして他のプリセットの分岐や、Flow では不要な交差判定をコンパイル時に除く。
#ifndef RIBBON_KIND
#define RIBBON_KIND 0
#endif
static const uint kind = RIBBON_KIND;

#if RIBBON_KIND >= 5
#include "materials.hlsl"
#endif

float4 shadeTrail(float best, float u, float across, float widthPx, uint segment) {
    float r2 = saturate(1-best);
    float glow = exp2((-6.7+3.6*energy)*r2)*smoothstep(0,0.4,best);
    float core = 1-smoothstep(0.006,0.065,r2);
    float body = exp2(-26*r2)*best;
    float a = saturate(glow*(0.32+0.24*charge) + body*0.46 + core*0.22);
    float3 bright = lerp(ice,hot,charge*charge*(kind==0 ? .18+.82*core : 1));
    float3 rgb = lerp(blue,bright,saturate(core*0.65+body*0.35+charge*glow*0.22));
    // 糸と幕は短くなっても光線に変えず、それぞれの形のまま消す。
    float focus = kind==1 || kind==2 ? 0 : 1-detail;
    [branch] if (kind > 0 && best>0 && focus<1) {
        float peakAlpha = a;
        float3 peakColor = rgb;
        float d = across;
        float taper = 1-smoothstep(.48,1,u);
        if (kind == 1) {
            // 面が細く折り重なった場所でも、薄い縁と折り目だけは残す。
            float w = max(.078,.85/max(widthPx,.01));
            float thread = exp2(-r2/(w*w))*min(1,.20/w);
            uint strand = segment / (MAX_SEGMENTS / 3);
            float sheen = .5+.5*sin(6*u+strand*2.0944-curtain.z);
            float pull = 1-smoothstep(.01,.17,u);
            float hem = strand==1 ? .11 : .34;
            a = saturate(.06*glow+(.11+.25*pull)*body+(hem+.29*sheen+.36*pull)*thread)*taper*smoothstep(0,.16,best);
            rgb = lerp(blue,bright,.46+.48*sheen);
            rgb = lerp(rgb,hot,.57*sheen*thread);
        } else if (kind == 2) {
            // Aurora：幕の裾だけを明るくして、折り目でも流れを見失わないようにする。
            a = saturate(.44*glow+(.47+.16*charge)*exp2(-20*r2))*taper;
            rgb = lerp(blue,ice,saturate(.58+.42*glow-.22*u));
            rgb = lerp(rgb,hot,(.33+.26*energy)*body);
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
            // 盛り上がった絵の具の片側に光源が映り込む。細い筆先では反射も弱める。
            float spec = (d-.36*width)/brush;
            float glint = exp2(-1.55*spec*spec)*.075/brush;
            float sheen = exp2(-.09*spec*spec);
            a = (1-smoothstep(.06-aa,.06+aa,border))*taper;
            // 筆圧が増すと穂先が分かれ、地色が細くのぞく。
            float bristle = exp2(-pow(abs(d-.67*width)/brush,2))*.075/brush;
            a *= 1-(.55+.22*energy)*bristle*smoothstep(.18,.62,u);
            float pool = smoothstep(0,.65,-d);
            float bounce = exp2(-.46*pow(abs(d+.68*width)/brush,2));
            rgb = lerp(pigment(1-shadowReduction),ice,ink*(1-.44*pool));
            rgb = lerp(rgb,1,saturate(.78*glint+.20*sheen+.22*bounce)*ink);
        }
        // ごく短い帯だけ糸や筆の模様を抑える。強く振っても固有の形を保つ。
        a = lerp(a,peakAlpha,focus);
        rgb = lerp(rgb,peakColor,focus);
    }
    a *= opacity;
    // 交差する線はそれぞれの色からαを決めてから重ねる。
    return translucent(float4(rgb*a,a),1,kind==0 || kind==3 ? 0 : 1);
}

float4 ribbonPS(float4 pos : SV_Position, nointerpolation uint group : TEXCOORD0,
                nointerpolation uint mask : TEXCOORD1) : SV_Target {
    float2 p = pos.xy + origin + viewportOffset;
    float4 own = bounds[group];
    if (any(p < own.xy) || any(p > own.zw)) discard;
#if RIBBON_KIND >= 5
    return materialPS(p,group,mask);
#else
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
#endif
}

float4 screenVS(uint id : SV_VertexID) : SV_Position {
    return float4(id == 1 ? 3 : -1, id == 2 ? -3 : 1, 0, 1);
}

// ClearView がない環境で変更領域を透明に戻す。
float4 screenPS(float4 pos : SV_Position) : SV_Target { return 0; }
