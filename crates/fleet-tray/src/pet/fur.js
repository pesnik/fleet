/* What the body looks like: flesh and fur over the skeleton of `body.js`.

   An animal is data (`COAT`): rounded shapes fixed to bones, how long the fur is
   on each, and a colour for every place. From that one skin is made when it
   starts, and bent by the bones on the graphics chip. The fur is that skin drawn
   many times, each time a little further out and with thinner hairs (Lengyel et
   al. 2001), combed along the body, pulled down by its weight and back by speed. */
const Fur=(()=>{
const mix=(a,b,t)=>a+(b-a)*t,clamp=(v,a,b)=>v<a?a:v>b?b:v,hyp=Math.hypot,ss=(a,b,x)=>{x=clamp((x-a)/(b-a),0,1);return x*x*(3-2*x)};
const sub=(a,b)=>[a[0]-b[0],a[1]-b[1],a[2]-b[2]],add=(a,b,k=1)=>[a[0]+b[0]*k,a[1]+b[1]*k,a[2]+b[2]*k],dot=(a,b)=>a[0]*b[0]+a[1]*b[1]+a[2]*b[2];
const cross=(a,b)=>[a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]],unit=a=>{const l=hyp(...a)||1;return[a[0]/l,a[1]/l,a[2]/l]};

/* The body laid out straight: x forward, y up, z to its right. */
const REST=(()=>{const p=[[-.56,.90,0],[-.20,.93,0],[.18,.92,0],[.50,.86,0],[.80,1.19,0]];
  for(let i=0;i<4;i++){const s=i%2?1:-1;p.push(...(i<2?[[.48,.72,s*.125],[.40,.42,s*.14],[.47,.19,s*.13],[.50,.05,s*.13]]:[[-.54,.80,s*.13],[-.42,.48,s*.155],[-.68,.30,s*.14],[-.60,.05,s*.14]]))}
  for(let i=0;i<7;i++)p.push([-.69-.2*i,.92,0]);return p})();
/* Bones: from, to, what they hang on. The head turns by itself, ears on it. */
const BONE=[[0,1,-1],[1,2,0],[2,3,1],[3,4,2],['head',4,3]];
for(const a of[5,9,13,17]){const up=a<13?2:0;BONE.push([a,a+1,up],[a+1,a+2,BONE.length],[a+2,a+3,BONE.length+1],['paw',a+3,BONE.length+2])}
for(let i=0;i<6;i++)BONE.push([21+i,22+i,i?BONE.length-1:0]);
BONE.push(['ear',4,4],['ear',4,4]);
const HEAD=4,FORE=[5,9],HIND=[13,17],TAIL0=21,EAR=27;

/* Rounded shapes: bone, from, radius, to, radius, fur length. Head shapes are
   measured from the middle of the head. */
const HS=1.24; // a kitten's head is large for its body
const hd=(a,b,c)=>[REST[4][0]+a*HS,REST[4][1]+b*HS,c*HS];
/* How one kind is built differently from another: a Persian has long fur, a
   ruff, a flat broad face and small ears set far apart. */
const CAT={fur:1,face:1,ruff:1,mane:.185,round:1,cheek:[.125,.130,-.10],muzzle:0,nose:-.050,ear:[1,1],earAt:[.185,.155],tail:[1,1],eye:1,deep:.040,brow:.10,iris:[[.62,.70,.16],[.16,.38,.12]],
  layers:1,sag:1,stand:0,fine:1,locks:0,whisk:0};
const PERSIAN={...CAT,fur:2.7,face:2.1,ruff:4.2,mane:.225,round:1.08,cheek:[.140,.142,-.110],muzzle:.050,nose:-.024,ear:[.60,.86],earAt:[.172,.172],tail:[.9,3.3],eye:1.16,deep:.056,brow:-.10,iris:[[.98,.52,.09],[.60,.22,.03]],
  layers:2,sag:1.25,stand:.6,fine:1.6,locks:.7,whisk:.030};
function shapes(f=CAT){
  const s=[],P=REST,up=(p,y,x=0,z=0)=>[p[0]+x,p[1]+y,p[2]+z],put=(bone,a,ra,b2,rb,fur,k=.10)=>{const z=bone===HEAD?HS:1;s.push({bone,a,ra:ra*z,b:b2,rb:rb*z,fur:fur*(bone===HEAD?f.face:bone>=TAIL0?f.tail[1]:f.fur),k:k*z})},m=f.muzzle,[cz,cr,cy]=f.cheek,R=f.round;
  put(0,up(P[0],-.03,-.02),.228*R,up(P[1],-.07),.255*R,.095);put(1,up(P[1],-.08),.255*R,up(P[2],-.10),.262*R,.095);put(2,up(P[2],-.10),.262*R,up(P[3],-.07,.02),.226*R,.10); // a round little body
  put(2,up(P[3],-.12,.08),.15,up(P[3],-.02,.12),.15,.13*f.ruff/f.fur);                // ruff
  put(3,up(P[3],.02,.03),f.mane,hd(-.10,-.08,0),.17,.10*f.ruff/f.fur);
  put(HEAD,hd(-.03,.01,-.05),.262,hd(-.03,.01,.05),.262,.055,.06);        // skull
  put(HEAD,hd(.06,cy,-cz),cr,hd(.06,cy,cz),cr,.085,.10);       // cheeks
  put(HEAD,hd(.205-m,-.095+m*.2,-.035-m*.3),.074,hd(.205-m,-.095+m*.2,.035+m*.3),.074,.022/f.face,.07); // muzzle
  put(HEAD,hd(.12-m,.03,0),.11,hd(.235-m*1.35,-.045+m*.5,0),.04,.022/f.face,.08);            // bridge of the nose
  put(HEAD,hd(.17-m*.6,-.165,0),.052,hd(.15-m*.6,-.165,0),.055,.03,.05);           // chin
  FORE.forEach((b,i)=>{const a=5+4*i,z=i?1:-1;put(b,up(P[a],-.01,-.02,-z*.02),.145,up(P[a+1],0),.100,.075);put(b+1,P[a+1],.094,P[a+2],.076,.055,.05);put(b+2,P[a+2],.074,up(P[a+3],.025),.074,.045,.05);
    put(b+3,up(P[a+3],.018,0),.074,up(P[a+3],.008,.06),.064,.032,.05)});
  HIND.forEach((b,i)=>{const a=13+4*i,z=i?1:-1;put(b,up(P[a],-.02,-.01,-z*.015),.205,up(P[a+1],.02,-.02),.128,.085);put(b+1,up(P[a+1],0,-.01),.112,P[a+2],.072,.06,.05);put(b+2,P[a+2],.068,up(P[a+3],.025),.070,.042,.05);
    put(b+3,up(P[a+3],.016,0),.072,up(P[a+3],.008,.075),.064,.032,.05)});
  for(let i=0;i<6;i++)put(TAIL0+i,P[21+i],mix(.088,.066,i/6)*f.tail[0],P[22+i],mix(.088,.066,(i+1)/6)*f.tail[0],.105,.010);
  [-1,1].forEach((z,i)=>s.push({bone:EAR+i,ear:z,form:f,fur:.030*f.face,k:.035}));
  return s}
const cone=(p,s)=>{const q=sub(p,s.a),c=sub(s.b,s.a),t=clamp(dot(q,c)/(dot(c,c)||1),0,1);return hyp(q[0]-c[0]*t,q[1]-c[1]*t,q[2]-c[2]*t)-mix(s.ra,s.rb,t)};
/* An ear: a leaf with a hollow front, leaning out. */
const EARAT=(z,f)=>hd(-.02,f.earAt[0],z*f.earAt[1]);
function ear(p,z,f){const[eh,ew]=f.ear,q=sub(p,EARAT(z,f)).map((v,i)=>v/HS/(i===1?eh:ew));const s=q[2]*z;const a=.30,ca=Math.cos(a),sa=Math.sin(a);const y=q[1]*ca+s*sa,w=s*ca-q[1]*sa,h=clamp(y/.30,0,1),half=.140*(1-h*h*.45-h*.50);
  const front=q[0]+.02*h,hollow=.045*(1-hyp(w/.11,(y-.10)/.22));
  const dx=Math.abs(front+(hollow>0?hollow*.7:0))-.018-.012*(1-h),dw=Math.abs(w)-half,dy=Math.max(-y-.05,y-.30);
  return Math.max(hyp(Math.max(dx,0),Math.max(dw,0))-.016,dy)*.9*HS*Math.min(eh,ew)}
const dist=(p,s)=>s.ear?ear(p,s.ear,s.form):cone(p,s);

/* Coats: the colour at a place on the laid-out body. `h` is the place on the head. */
const hash=(x,y,z)=>{const t=Math.sin(x*127.1+y*311.7+z*74.7)*43758.5453;return t-Math.floor(t)};
function noise(x,y,z){const X=Math.floor(x),Y=Math.floor(y),Z=Math.floor(z),f=t=>t*t*(3-2*t),a=f(x-X),b=f(y-Y),c=f(z-Z),h=(i,j,k)=>hash(X+i,Y+j,Z+k);
  return mix(mix(mix(h(0,0,0),h(1,0,0),a),mix(h(0,1,0),h(1,1,0),a),b),mix(mix(h(0,0,1),h(1,0,1),a),mix(h(0,1,1),h(1,1,1),a),b),c)}
const rgb=h=>[h>>16&255,h>>8&255,h&255].map(v=>(v/255)**2.2);
const C3=(a,b,t)=>[mix(a[0],b[0],t),mix(a[1],b[1],t),mix(a[2],b[2],t)],PINK=rgb(0xf5b8b0),CREAM=rgb(0xfdf3e7);
/* Stripes like a tabby's: across the back and the legs, rings on the tail, lines
   up from the brow. White below, as much as `white` says. */
const tabby=(base,deep,white,lid)=>({lid:[lid,lid],at(p,h,bone){
  const m=noise(p[0]*9,p[1]*9,p[2]*9),m2=noise(p[0]*4,p[1]*4,p[2]*4+9);
  if(bone===HEAD||bone>=EAR){const lines=ss(.35,.9,Math.cos(h[2]*44))*ss(.10,.17,h[1])*ss(-.12,.02,h[0]),cheek=ss(.5,.95,Math.sin((h[1]+h[0]*.3)*52))*ss(.10,.02,h[0])*ss(.12,.2,Math.abs(h[2]))*ss(.1,-.02,h[1]);
    let c=C3(base,deep,Math.max(lines,cheek)*.85);c=C3(c,CREAM,ss(.02,-.06,h[1]-.02+Math.abs(h[2])*.35+m*.03)*ss(.02,.14,h[0])*Math.max(white,.75));
    if(bone>=EAR&&h[0]>-.028)c=C3(c,PINK,.75*ss(.18,.24,h[1]));return c}
  if(bone>=TAIL0)return C3(base,deep,p[0]<-1.78?1:ss(.3,.8,Math.sin(p[0]*30+m)));
  if(p[1]<.035)return PINK;
  const spine=ss(.06,.02,Math.abs(p[2]))*ss(.95,1.02,p[1]),s=ss(.25,.85,Math.sin((bone<4?p[0]*24:p[1]*38)+m*3.2+m2*2));
  let c=C3(base,deep,Math.max(spine,s*(p[1]>.62||bone>=4&&p[1]>.2?.9:.35)));return C3(c,CREAM,Math.max(ss(.74,.60,p[1]-.10*(m2-.5))*(bone<4?1:.0),(p[1]<.17+.1*m2)*1)*white)}});
const COAT={
  persian:{form:PERSIAN,lid:[rgb(0xf3e4d0),rgb(0xf3e4d0)],at(p,h,bone){ // cream, warmer where a Persian's coat is
    const base=rgb(0xf8ecdb),warm=rgb(0xe3bd8f),m=noise(p[0]*7,p[1]*7,p[2]*7),m2=noise(p[0]*2.4+5,p[1]*2.4,p[2]*2.4);
    if(bone===HEAD||bone>=EAR){let c=C3(base,warm,.55*ss(.10,.22,h[1]+m*.05)+.45*Math.exp(-(h[2]**2+(h[1]+.02)**2)/.006)*ss(.08,.16,h[0]));
      if(bone>=EAR){c=C3(c,warm,.5);if(h[0]>-.028)c=C3(c,PINK,.6*ss(.18,.24,h[1]))}return c}
    if(bone>=TAIL0)return C3(base,warm,.35+.4*m);if(p[1]<.035)return PINK;
    return C3(base,warm,ss(.72,1.02,p[1])*(.45+.4*m2)+.12*m)}},
  calico:{lid:[rgb(0xf0a04b),rgb(0xf7eadc)],at(p,h,bone){ // cream, ginger, and a little dark
    const ginger=rgb(0xf0a04b),deep=rgb(0xd67a2c),dark=rgb(0x57463f),n=noise(p[0]*2.6+3,p[1]*2.6,p[2]*3+7),m=noise(p[0]*9,p[1]*9,p[2]*9);
    if(bone===HEAD||bone>=EAR){ // ginger over the left eye, dark at the other ear
      const e=noise(h[0]*7,h[1]*7,h[2]*7)*.06,g=ss(.0,.04,-h[2]-.035+e)*ss(-.01,.06,h[1]-h[0]*.45+.02+e),d=ss(.0,.04,h[2]-.055+e)*ss(.05,.10,h[1]-h[0]*.55+e);
      let c=C3(C3(CREAM,ginger,g),dark,d*.92);if(bone>=EAR&&h[0]>-.028)c=C3(c,PINK,.8*ss(.18,.24,h[1]));
      return C3(c,PINK,.55*Math.exp(-((Math.abs(h[2])-.17)**2+(h[1]+.10)**2)/.004)*ss(.08,.16,h[0]))}
    const gin=C3(ginger,deep,ss(.55,.95,.5+.5*Math.sin(p[0]*26+m*3+p[1]*5))*.75);if(bone>=TAIL0)return p[0]<-1.72?CREAM:gin;if(p[1]<.035)return PINK;
    const top=ss(.70,.86,p[1]);let g=top*ss(.47,.55,n+.10*(p[0]<-.2));if(bone>=HIND[0]&&bone<HIND[0]+2)g=Math.max(g,ss(.46,.56,n+.06)*ss(.42,.56,p[1]));
    return C3(C3(CREAM,gin,g),dark,top*ss(.60,.66,noise(p[0]*3.1+11,p[1]*2,p[2]*3.3+2))*.9)}},
  ginger:tabby(rgb(0xf3ab58),rgb(0xcf7226),1,rgb(0xf0a852)),
  grey:tabby(rgb(0xa3a7ae),rgb(0x565b66),.9,rgb(0x9ca0a8)),
  black:{lid:[rgb(0x3a3640),rgb(0x3a3640)],at(p,h,bone){const b=rgb(0x3d3944),m=noise(p[0]*5,p[1]*5,p[2]*5); // in a dinner jacket
    if(bone===HEAD||bone>=EAR){let c=C3(b,CREAM,ss(.035,-.0,Math.abs(h[2])*1.1+h[1]*.75+.02+m*.02)*ss(.1,.17,h[0]));if(bone>=EAR&&h[0]>-.028)c=C3(c,PINK,.6*ss(.18,.24,h[1]));return c}
    if(bone>=TAIL0)return p[0]<-1.8?CREAM:b;if(p[1]<.035)return PINK;
    return C3(b,CREAM,Math.max(ss(.40,.52,p[0]-Math.abs(p[2])*.6)*ss(1.1,.95,p[1])*(bone<4),(p[1]<(bone<13?.15:.24)+m*.05)*1))}},
};

for(const c of Object.values(COAT))c.form??=CAT;

/* Skin from the shapes: a net over the surface (surface nets). */
function skin(coat,C=.024){
  const f=coat.form,S=shapes(f);
  const box=S.map(s=>{const m=s.ear?.06:Math.max(s.ra,s.rb),e=s.ear?EARAT(s.ear,f):null,a=e||s.a,c=e?[e[0],e[1]+.40,e[2]+s.ear*.18]:s.b;return[0,1,2].map(i=>[Math.min(a[i],c[i])-m-.14,Math.max(a[i],c[i])+m+.14])});
  // The net reaches around all of them: where it ended too soon, the skin had a hole.
  const lo=[0,1,2].map(i=>Math.min(...box.map(b=>b[i][0]))),n=lo.map((l,i)=>Math.ceil((Math.max(...box.map(b=>b[i][1]))-l)/C)+1),[X,Y,Z]=n,F=new Float32Array(X*Y*Z).fill(1);
  const at=(i,j,k)=>i+X*(j+Y*k),smin=(a,b,k)=>{const h=Math.max(k-Math.abs(a-b),0)/k;return Math.min(a,b)-h*h*k*.25};
  S.forEach((s,t)=>{const r=box[t].map((b,i)=>[Math.max(0,Math.floor((b[0]-lo[i])/C)),Math.min(n[i]-1,Math.ceil((b[1]-lo[i])/C))]);
    for(let k=r[2][0];k<=r[2][1];k++)for(let j=r[1][0];j<=r[1][1];j++)for(let i=r[0][0];i<=r[0][1];i++){const q=at(i,j,k),d=dist([lo[0]+i*C,lo[1]+j*C,lo[2]+k*C],s);F[q]=F[q]>=1?d:smin(F[q],d,s.k)}});
  const E8=[],V=[],id=new Int32Array(X*Y*Z).fill(-1),I=[];
  for(let k=0;k<Z-1;k++)for(let j=0;j<Y-1;j++)for(let i=0;i<X-1;i++){
    let m=0,cx=0,cy=0,cz=0,c=0;const e=E8;for(let t=0;t<8;t++){e[t]=F[at(i+(t&1),j+(t>>1&1),k+(t>>2))];if(e[t]<0)m|=1<<t}
    if(!m||m===255)continue;
    for(let t=0;t<8;t++)for(const bit of[1,2,4]){const u=t|bit;if(u===t)continue;if((m>>t&1)===(m>>u&1))continue;const w=e[t]/(e[t]-e[u]);cx+=(t&1)+(bit===1?w:0);cy+=(t>>1&1)+(bit===2?w:0);cz+=(t>>2)+(bit===4?w:0);c++}
    id[at(i,j,k)]=V.length;V.push([lo[0]+(i+cx/c)*C,lo[1]+(j+cy/c)*C,lo[2]+(k+cz/c)*C])}
  for(let k=1;k<Z-1;k++)for(let j=1;j<Y-1;j++)for(let i=1;i<X-1;i++){const a=F[at(i,j,k)]<0;
    const quad=(b,v)=>{if(v.some(t=>t<0))return;a?I.push(v[0],v[1],v[2],v[0],v[2],v[3]):I.push(v[0],v[2],v[1],v[0],v[3],v[2])};
    if(a!==F[at(i+1,j,k)]<0)quad(0,[id[at(i,j-1,k-1)],id[at(i,j,k-1)],id[at(i,j,k)],id[at(i,j-1,k)]]);
    if(a!==F[at(i,j+1,k)]<0)quad(1,[id[at(i-1,j,k-1)],id[at(i-1,j,k)],id[at(i,j,k)],id[at(i,j,k-1)]]);
    if(a!==F[at(i,j,k+1)]<0)quad(2,[id[at(i-1,j-1,k)],id[at(i,j-1,k)],id[at(i,j,k)],id[at(i-1,j,k)]])}
  const field=p=>{let d=1;S.forEach((s,t)=>{if(box[t].every((b,i)=>p[i]>b[0]&&p[i]<b[1])){const e=dist(p,s);d=d>=1?e:smin(d,e,s.k)}});return d};
  // What hangs on what: a place moves only with its own bone and its neighbours.
  const kin=BONE.map((b,i)=>new Set([i,b[2],...BONE.map((c,j)=>c[2]===i?j:-1)]));
  const M=V.length,pos=new Float32Array(M*3),nor=new Float32Array(M*3),comb=new Float32Array(M*4),col=new Float32Array(M*4),bi=new Uint8Array(M*4),bw=new Float32Array(M*4);
  V.forEach((p,i)=>{
    const e=.012,nn=unit([field([p[0]+e,p[1],p[2]])-field([p[0]-e,p[1],p[2]]),field([p[0],p[1]+e,p[2]])-field([p[0],p[1]-e,p[2]]),field([p[0],p[1],p[2]+e])-field([p[0],p[1],p[2]-e])]);
    const by=new Map;let fur=0,fw=0;S.forEach((s,t)=>{if(!box[t].every((b,j)=>p[j]>b[0]&&p[j]<b[1]))return;const d=dist(p,s),w=Math.exp(-Math.max(d,-.05)/.018);fur+=w*s.fur;fw+=w;const o=by.get(s.bone);if(o==null||d<o)by.set(s.bone,d)});
    fur/=fw||1;const l=[...by].sort((a,b)=>a[1]-b[1]),near=l[0][0],d0=l[0][1];
    const ws=l.filter(([b])=>kin[near].has(b)).map(([b,d])=>[b,Math.exp(-(d-d0)/(near>=TAIL0&&near<EAR?.02:.035))]).filter(w=>w[1]>.02).slice(0,4),sum=ws.reduce((a,w)=>a+w[1],0);
    ws.forEach(([b,w],j)=>{bi[i*4+j]=b;bw[i*4+j]=w/sum});
    // Combed from the nose back along the body, down the legs, and to the tip of the tail.
    const h=sub(p,REST[4]).map(v=>v/HS),onHead=near===HEAD||near>=EAR;let c=near>=EAR?[0,1,0]:onHead?unit([-.9-(h[0]>.1?.2:0),h[1]>0?.35:-.5,h[2]*2.2]):near<4?[-1,-.45,0]:near<TAIL0?[(near-5)%4===3?.5:-.25,-1,0]:[-1,-.1,0];
    c=unit(add(c,nn,-dot(c,nn)));
    if(onHead&&near===HEAD){ // short around the eyes and the mouth
      for(const z of[-1,1]){const r=hyp(h[0]-.205+f.muzzle*.35,h[1]-.020,h[2]-z*.122)/f.eye;fur*=mix(.10/coat.form.face**2,1,ss(.08*coat.form.eye**.5,.16,r))}}
    // Places that see little of the sky are darker.
    let ao=0;for(const r of[.05,.11,.20])ao+=clamp((r-field(add(p,nn,r)))/r,0,1);ao=1-clamp(ao/3,0,1)*.75;
    pos.set(p,i*3);nor.set(nn,i*3);comb.set([...c,fur],i*4);col.set([...coat.at(p,h,near),ao],i*4)});
  // How far forward the face is at a height and side, both measured on the head.
  const face=(y,z)=>{let a=.34;while(a>0&&field(hd(a,y,z))>0)a-=.002;return a};
  return{pos,nor,comb,col,bi,bw,face,idx:new Uint32Array(I),n:I.length}}

/* Hairs: how far it is to the nearest of many scattered points. */
function hairs(){const T=64,K=9,pt=[];for(let i=0;i<K*K*K;i++)pt.push([hash(i,1,2),hash(i,3,5),hash(i,7,11)]);const D=new Uint8Array(T*T*T*2);
  for(let z=0;z<T;z++)for(let y=0;y<T;y++)for(let x=0;x<T;x++){const p=[x/T*K,y/T*K,z/T*K],c=p.map(Math.floor);let m=9,who=0;
    for(let a=-1;a<2;a++)for(let b=-1;b<2;b++)for(let d=-1;d<2;d++){const X=(c[0]+a+K)%K,Y=(c[1]+b+K)%K,Z=(c[2]+d+K)%K,q=X+K*(Y+K*Z),o=pt[q],r=(c[0]+a+o[0]-p[0])**2+(c[1]+b+o[1]-p[1])**2+(c[2]+d+o[2]-p[2])**2;if(r<m){m=r;who=q}}
    const j=(x+T*(y+T*z))*2;D[j]=Math.min(255,Math.sqrt(m)*255);D[j+1]=hash(who,13,17)*255}
  return[D,T]}

const LIGHT=`uniform float sunny;vec3 lit(vec3 n){const vec3 L=normalize(vec3(-.45,.75,.62));float d=clamp(dot(n,L)*.62+.38,0.,1.);
  return (vec3(1.02,.98,.93)*d*.92+mix(vec3(.30,.26,.30),vec3(.50,.54,.62),n.y*.5+.5)*.42)*mix(vec3(1.),vec3(1.14,1.,.80),sunny);}
vec3 tone(vec3 c){c=c*1.02;c=mix(c,c*c*(3.-2.*c),.18);return pow(clamp(c,0.,1.),vec3(1./2.2));}`;
const CAM=`uniform vec4 V;uniform vec2 T;vec4 cam(vec3 p){vec3 q=p-vec3(V.xy,0.);return vec4(q.x*V.z,(q.y-q.z*T.x)*V.w,-(q.z*T.y+q.y*T.x)*.2,1.);}`; // looking down a little: what is nearer draws lower, and a height is a height everywhere
const VS=`#version 300 es
precision highp float;layout(location=0)in vec3 p;layout(location=1)in vec3 n;layout(location=2)in vec4 c;layout(location=3)in vec4 k;layout(location=4)in uvec4 bi;layout(location=5)in vec4 bw;
uniform vec4 B[${BONE.length*3}];uniform vec3 wind;uniform float LN,puff,gfl,big,sag,stand;${CAM}
out vec3 N,Q,K;out float H,A,Z;
void main(){vec4 r0=vec4(0),r1=vec4(0),r2=vec4(0);for(int i=0;i<4;i++){int b=int(bi[i])*3;r0+=B[b]*bw[i];r1+=B[b+1]*bw[i];r2+=B[b+2]*bw[i];}
  vec4 q=vec4(p,1);vec3 w=vec3(dot(r0,q),dot(r1,q),dot(r2,q));
  N=normalize(vec3(dot(r0.xyz,n),dot(r1.xyz,n),dot(r2.xyz,n)));vec3 c2=normalize(vec3(dot(r0.xyz,c.xyz),dot(r1.xyz,c.xyz),dot(r2.xyz,c.xyz))+1e-4);
  H=(float(gl_InstanceID)+.0)/LN;float l=c.w*(1.+puff*1.3)*big;vec3 d=normalize(N*(1.-.42*H+puff+stand)+c2*(.35+.75*H)*(1.-stand*.45)+(vec3(0,-.30*sag,0)+wind)*H);
  w+=d*l*H;w.y=max(w.y,gfl+.004*H);Q=p;K=k.rgb;A=k.a;Z=l;gl_Position=cam(w);}`;
const FS=`#version 300 es
precision highp float;precision highp sampler3D;in vec3 N,Q,K;in float H,A,Z;out vec4 O;uniform sampler3D S;uniform float fine,locks;${LIGHT}
void main(){vec2 s=texture(S,Q*5.6*fine).rg;vec2 m=texture(S,Q*1.9).rg;
  float h=H*(1.+(.5*(1.-s.g)+locks*(m.r*.7+(1.-m.g)*.45))*step(.001,H));                     // hairs are not all as long
  if(H>0.&&(s.r>.78*sqrt(max(0.,1.-h))+.02||h>1.))discard;
  vec3 n=normalize(N);float root=mix(.50,1.04,smoothstep(0.,.75,H+max(0.,.5-Z*8.)));
  vec3 c=K*root*(.90+.20*s.g)*(.93+.14*m.r)*(1.-locks*.22*m.r*H);float rim=pow(1.-clamp(n.z*.95+n.y*.15,0.,1.),2.5);
  O=vec4(tone(c*lit(n)*mix(1.,A,.85)+K*rim*.22*H*A),1.);}`;
const VS2=`#version 300 es
precision highp float;layout(location=0)in vec3 p;layout(location=1)in vec3 n;layout(location=2)in vec4 c;uniform vec4 B[3];${CAM}out vec3 N,Q;out vec4 K;
void main(){vec4 q=vec4(p,1);vec3 w=vec3(dot(B[0],q),dot(B[1],q),dot(B[2],q));N=vec3(dot(B[0].xyz,n),dot(B[1].xyz,n),dot(B[2].xyz,n));Q=p;K=c;gl_Position=cam(w);}`;
const FS2=`#version 300 es
precision highp float;in vec3 N,Q;in vec4 K;out vec4 O;uniform vec4 E;uniform vec4 E2;uniform vec3 lid,ir0,ir1;uniform int mode;${LIGHT}
void main(){vec3 n=normalize(N);
  if(mode==1){ // an eye: Q is the place on a ball; E gaze x, y, pupil, lid; E2 lower lid, side
    vec3 q=normalize(Q);vec2 u=q.zy;float open=E.w;
    float top=mix(-.25,.98,open)-u.x*u.x*.55+E2.y*u.x*E2.z,low=mix(-.98,-.05,E2.x)+u.x*u.x*mix(.30,-.55,E2.x);low=mix(top+.001,low,smoothstep(.02,.22,open));
    if(u.y>top||u.y<low){float e=min(abs(u.y-top),abs(u.y-low));vec3 c=mix(lid*.32,lid,smoothstep(.04,.24,e));O=vec4(tone(c*lit(n)),1.);return;}
    vec2 g=u-E.xy*.30;float r=length(g),a=atan(g.y,g.x);
    vec3 iris=mix(ir0,ir1,smoothstep(.25,.82,r))*(.86+.14*sin(a*22.+sin(a*7.)*2.));iris*=mix(.45,1.25,smoothstep(.55,-.65,g.y));
    float pw=mix(.10,.62,E.z),pu=length(vec2(g.x/pw,g.y/mix(.60,.66,E.z)));
    vec3 c=mix(iris,vec3(.012,.010,.016),1.-smoothstep(.90,1.06,pu));c=mix(c,vec3(.02,.015,.02),smoothstep(.80,.90,r));
    c*=mix(.35,1.,smoothstep(0.,.30,top-u.y));
    float gl=1.-smoothstep(.14,.18,length((u-vec2(-.28*E2.y*E2.y-.02,.34))*vec2(1.,.9)));float g2=1.-smoothstep(.06,.10,length(u-vec2(.26,-.26)));
    c=c+vec3(1.)*gl+vec3(.45)*g2;O=vec4(tone(c*.98),1.);return;}
  if(mode==2){O=vec4(pow(lid,vec3(1./2.2))*(.82+.25*n.y),1.);return;}
  vec3 c=K.rgb*lit(n);vec3 r=reflect(vec3(0,0,-1),n);float sp=pow(clamp(dot(r,normalize(vec3(-.45,.75,.62))),0.,1.),24.);
  O=vec4(tone(c+sp*(K.a<1.5?K.a:0.)+(K.a>1.5?K.rgb*.5:vec3(0))),1.);}`;
const FSS=`#version 300 es
precision highp float;in vec2 u;out vec4 O;uniform vec4 D[9];uniform vec4 C;void main(){float a=0.;for(int i=0;i<9;i++){vec2 d=(u-D[i].xy)/vec2(D[i].z,D[i].z*.42);a+=D[i].w*exp(-dot(d,d));}a=1.-exp(-a);O=vec4(C.rgb*a,a)*C.a;}`;
const DARK=[.06,.04,.10,.42]; // the colour of a shadow, and how dark
const VSS=`#version 300 es
precision highp float;layout(location=0)in vec2 p;uniform vec4 V;uniform vec2 T;uniform vec4 W;out vec2 u;void main(){vec2 w=mix(W.xy,W.zw,p);u=w;vec2 q=vec2(w.x-V.x,(gfl-V.y)-w.y*T.x);gl_Position=vec4(q.x*V.z,q.y*V.w,.99,1.);}`.replace('uniform vec4 W;','uniform vec4 W;uniform float gfl;');
// The same on the wall behind, at depth gfl: shadows of what hangs on it, clouds, a sun.
const VSW=`#version 300 es
precision highp float;layout(location=0)in vec2 p;uniform vec4 V;uniform vec2 T;uniform vec4 W;uniform float gfl;out vec2 u;void main(){vec2 w=mix(W.xy,W.zw,p);u=w;vec2 q=vec2(w.x-V.x,(w.y-V.y)-gfl*T.x);gl_Position=vec4(q.x*V.z,q.y*V.w,.995,1.);}`;
// Light and sky: colours as they are, no shading; in the world, or (clip) over the whole picture.
const VSF=`#version 300 es
precision highp float;layout(location=0)in vec3 p;layout(location=1)in vec4 c;uniform vec4 V;uniform vec2 T;uniform int clip;out vec4 K;
void main(){K=c;if(clip==1){gl_Position=vec4(p.xy,.999,1.);return;}vec3 q=p-vec3(V.xy,0.);gl_Position=vec4(q.x*V.z,(q.y-q.z*T.x)*V.w,.998,1.);}`;
const FSF=`#version 300 es
precision highp float;in vec4 K;out vec4 O;void main(){O=K;}`;

/* Small hard things: nose, cap, what it plays and works with. */
function mesh(){const P=[],Nn=[],C=[],I=[];const m={
  v(p,n,c){P.push(...p);Nn.push(...n);C.push(...c);return P.length/3-1},
  // A shape turned around the y axis: pairs of radius and height.
  turn(line,c,at=[0,0,0],seg=28,sz=1,f=null){const s=P.length/3;line.forEach(([r,y],i)=>{const a=line[Math.max(0,i-1)],b=line[Math.min(line.length-1,i+1)],ny=a[0]-b[0],nr=b[1]-a[1],l=hyp(ny,nr)||1;for(let k=0;k<=seg;k++){const t=k/seg*2*Math.PI,x=Math.cos(t),z=Math.sin(t);let q=[at[0]+r*x,at[1]+y,at[2]+r*z*sz];if(f)q=f(q);m.v(q,[nr/l*x,ny/l,nr/l*z],c)}});
    for(let i=0;i<line.length-1;i++)for(let k=0;k<seg;k++){const a=s+i*(seg+1)+k,b=a+seg+1;I.push(a,b,a+1,a+1,b,b+1)}return m},
  ball(r,c,at=[0,0,0],sq=[1,1,1]){const l=[];for(let i=0;i<=14;i++){const t=-Math.PI/2+i/14*Math.PI;l.push([r*Math.cos(t),r*Math.sin(t)])}return m.turn(l,c,[0,0,0],24,1,q=>[at[0]+q[0]*sq[0],at[1]+q[1]*sq[1],at[2]+q[2]*sq[2]])},
  box(a,b,c){const f=[[0,1,2],[1,2,0],[2,0,1]];for(const[i,j,k]of f)for(const s of[0,1]){const q=(u,w)=>{const p=[0,0,0];p[i]=s?b[i]:a[i];p[j]=u?b[j]:a[j];p[k]=w?b[k]:a[k];return p},n=[0,0,0];n[i]=s?1:-1;const t=[[0,0],[1,0],[1,1],[0,1]].map(([u,w])=>m.v(q(u,w),n,c));I.push(t[0],t[1],t[2],t[0],t[2],t[3])}return m},
  tri(a,b,c){I.push(a,b,c)},
  strip(pts,w,c,n=[1,0,0]){pts.forEach((p,i)=>{const a=pts[Math.max(0,i-1)],b=pts[Math.min(pts.length-1,i+1)],d=unit(sub(b,a)),s=unit(cross(d,n)),ww=typeof w==='function'?w(i/(pts.length-1)):w;m.v(add(p,s,ww),n,c);m.v(add(p,s,-ww),n,c);if(i){const t=P.length/3;I.push(t-4,t-3,t-2,t-3,t-1,t-2)}});return m},
  done(gl){const a=gl.createVertexArray();gl.bindVertexArray(a);[[P,3],[Nn,3],[C,4]].forEach(([d,s],i)=>{gl.bindBuffer(gl.ARRAY_BUFFER,gl.createBuffer());gl.bufferData(gl.ARRAY_BUFFER,new Float32Array(d),gl.STATIC_DRAW);gl.enableVertexAttribArray(i);gl.vertexAttribPointer(i,s,gl.FLOAT,false,0,0)});
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER,gl.createBuffer());gl.bufferData(gl.ELEMENT_ARRAY_BUFFER,new Uint16Array(I),gl.STATIC_DRAW);return{a,n:I.length}}};return m}
const col=(h,s=.15)=>[...rgb(h),s];
const program=(gl,v,f)=>{const p=gl.createProgram();for(const[t,s]of[[gl.VERTEX_SHADER,v],[gl.FRAGMENT_SHADER,f]]){const h=gl.createShader(t);gl.shaderSource(h,s);gl.compileShader(h);if(!gl.getShaderParameter(h,gl.COMPILE_STATUS))throw Error(gl.getShaderInfoLog(h)+s);gl.attachShader(p,h)}gl.linkProgram(p);if(!gl.getProgramParameter(p,gl.LINK_STATUS))throw Error(gl.getProgramInfoLog(p));const u={};for(let i=gl.getProgramParameter(p,gl.ACTIVE_UNIFORMS);i--;){const n=gl.getActiveUniform(p,i).name;u[n.replace('[0]','')]=gl.getUniformLocation(p,n)}return{p,u}};
const unitQuad=gl=>{const q=gl.createVertexArray();gl.bindVertexArray(q);gl.bindBuffer(gl.ARRAY_BUFFER,gl.createBuffer());gl.bufferData(gl.ARRAY_BUFFER,new Float32Array([0,0,1,0,0,1,1,1]),gl.STATIC_DRAW);gl.enableVertexAttribArray(0);gl.vertexAttribPointer(0,2,gl.FLOAT,false,0,0);return q};
/* Soft round blots on a plane: up to nine at a time, any number in all. `q`: the
   plane's height (`g`, of a floor) or depth (of a wall), the blots (`l`: x, then z
   on a floor or y on a wall, size, how much), and their colour (`c`; else `DARK`). */
function blots(gl,p,quad,q){gl.useProgram(p.p);gl.uniform4fv(p.u.C,q.c||DARK);gl.uniform1f(p.u.gfl,q.g);gl.bindVertexArray(quad);
  for(let i=0;i<q.l.length;i+=9){const D=new Float32Array(36);let a=1e9,c=-1e9,lo=1e9,hi=-1e9;
    for(let k=0;k<9;k++){const e=q.l[i+k]||[0,0,1,0];D.set(e,k*4);if(q.l[i+k]){a=Math.min(a,e[0]-e[2]*2.4);c=Math.max(c,e[0]+e[2]*2.4);lo=Math.min(lo,e[1]-e[2]*1.1);hi=Math.max(hi,e[1]+e[2]*1.1)}} // an empty one is no blot, and not a zero size
    gl.uniform4fv(p.u.D,D);gl.uniform4f(p.u.W,a,lo,c,hi);gl.drawArrays(gl.TRIANGLE_STRIP,0,4)}}

const Make=function(canvas,kind='calico'){
const gl=canvas.getContext('webgl2',{alpha:true,premultipliedAlpha:true,antialias:false,depth:false,powerPreference:'low-power',preserveDrawingBuffer:!!Fur.keep});
if(!gl)throw Error('no WebGL 2');
const prog=(v,f)=>program(gl,v,f);
const fur=prog(VS,FS),hard=prog(VS2,FS2),shade=prog(VSS,FSS);
const coat=COAT[kind]||COAT.calico,form=coat.form,NOSE=form.nose,DY=NOSE+.050;
function load(s){const vao=gl.createVertexArray();gl.bindVertexArray(vao);
[[s.pos,3],[s.nor,3],[s.comb,4],[s.col,4],[s.bi,4],[s.bw,4]].forEach(([d,n],i)=>{gl.bindBuffer(gl.ARRAY_BUFFER,gl.createBuffer());gl.bufferData(gl.ARRAY_BUFFER,d,gl.STATIC_DRAW);gl.enableVertexAttribArray(i);i===4?gl.vertexAttribIPointer(i,4,gl.UNSIGNED_BYTE,0,0):gl.vertexAttribPointer(i,n,gl.FLOAT,false,0,0)});
gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER,gl.createBuffer());gl.bufferData(gl.ELEMENT_ARRAY_BUFFER,s.idx,gl.STATIC_DRAW);return{vao,n:s.n}}
const s=skin(coat),grown=load(s);let small=null; // the same skin in fewer pieces, for kittens
const[hd3,T]=hairs();gl.bindTexture(gl.TEXTURE_3D,gl.createTexture());gl.pixelStorei(gl.UNPACK_ALIGNMENT,1);gl.texImage3D(gl.TEXTURE_3D,0,gl.RG8,T,T,T,0,gl.RG,gl.UNSIGNED_BYTE,hd3);gl.texParameteri(gl.TEXTURE_3D,gl.TEXTURE_MIN_FILTER,gl.LINEAR);gl.texParameteri(gl.TEXTURE_3D,gl.TEXTURE_MAG_FILTER,gl.LINEAR);

/* Things on the head, measured from its middle. */
const EYE=s.face(.012,.124)-form.deep;
const ball=mesh().ball(1,col(0xffffff)).done(gl);
const nose=mesh().ball(.034,col(0xe88f8c,.35),[s.face(NOSE,0)+.004,NOSE,0],[.75,.72,1.25]).done(gl);
const lips=(()=>{const m=mesh(),c=col(0x6b4038,0);for(const z of[-1,1]){const l=[];for(let i=0;i<=10;i++){const t=i/10;const y=DY*.6-.100-.034*Math.sin(t*Math.PI*.85)+.012*t,q=z*.074*t;l.push([s.face(y,q)+.026,y,q])}m.strip(l,t=>.0075*(1-.5*t),c)}m.strip([NOSE-.020,(NOSE-.020+DY*.6-.100)/2,DY*.6-.100].map(y=>[s.face(y,0)+.026,y,0]),.006,c);return m.done(gl)})();
const MOUTH=s.face(-.115+DY*.6,0)-.005;
const mouth=mesh().ball(1,col(0x7a2b34,.1)).ball(.62,col(0xe77f86,.2),[.45,-.42,0],[.8,.55,.95]).done(gl);
const whisk=(()=>{const m=mesh(),c=col(0xffffff,2);for(const z of[-1,1])for(let k=0;k<3;k++){const l=[];for(let i=0;i<=8;i++){const t=i/8;l.push([s.face(-.09,.07)+.02+form.whisk*(1+t)-.12*t,-.085-.02*k+(.035-.03*k)*t*2-.05*t*t,z*(.070+.30*t)])}m.strip(l,t=>.0050*(1-.7*t),c)}return m.done(gl)})();
const cap=(()=>{const w=col(0xfffdfb,.15),v=col(0x5b4be6,.35),d=col(0x4437b8,.3),m=mesh();
  m.turn([[.150,-.03],[.156,.012],[.154,.055],[.150,.060]],v).turn([[.150,.055],[.196,.095],[.200,.112],[.185,.132],[.12,.148],[0,.152]],w);
  for(const[up,k]of[[1,v],[-1,d]]){let p=null;for(let i=0;i<=16;i++){const t=(-.5+i/16)*2.2,x=Math.cos(t),z=Math.sin(t),o=.095*Math.cos(t*.7),n=[.15,up,0],q=[m.v([.150*x,.012+up*.004,.150*z],n,k),m.v([.150*x+o,-.016+up*.004,.158*z],n,k)];if(p){m.tri(p[0],p[1],q[0]);m.tri(p[1],q[1],q[0])}p=q}}
  const f=(a,b)=>m.box([.15,a[1],-b[0]],[.207,b[1],-a[0]],v);f([-.030,.070],[-.014,.130]);f([-.030,.116],[.030,.130]);f([-.030,.090],[.020,.103]); // Fleet's F
  return m.done(gl)})();
const collar=(()=>{const m=mesh(),l=[];for(let i=0;i<=8;i++){const a=i/8*2*Math.PI;l.push([.232+.026*Math.cos(a),.030*Math.sin(a)])}return m.turn(l,col(0xffffff,2)).done(gl)})();
const things={};
function thing(name,make){const m=mesh();make(m,col);things[name]=m.done(gl)}
const quad=unitQuad(gl);

/* Drawn at twice the size into its own picture, then made smaller: hairs stay fine. */
let fb=null,fb2=null,w=0,h=0;const SS=2;
function size(W,H){canvas.width=W;canvas.height=H;w=W*SS;h=H*SS;if(fb){[fb,fb2].forEach(f=>{f.b.forEach(r=>gl.deleteRenderbuffer(r));gl.deleteFramebuffer(f.f)})}
  const mk=()=>{const f=gl.createFramebuffer(),c=gl.createRenderbuffer(),d=gl.createRenderbuffer();gl.bindFramebuffer(gl.FRAMEBUFFER,f);gl.bindRenderbuffer(gl.RENDERBUFFER,c);gl.renderbufferStorage(gl.RENDERBUFFER,gl.RGBA8,w,h);gl.framebufferRenderbuffer(gl.FRAMEBUFFER,gl.COLOR_ATTACHMENT0,gl.RENDERBUFFER,c);gl.bindRenderbuffer(gl.RENDERBUFFER,d);gl.renderbufferStorage(gl.RENDERBUFFER,gl.DEPTH_COMPONENT24,w,h);gl.framebufferRenderbuffer(gl.FRAMEBUFFER,gl.DEPTH_ATTACHMENT,gl.RENDERBUFFER,d);return{f,b:[c,d]}};
  fb=mk();fb2={f:null,b:[]}}

/* Bones, from where the points of the body are. */
const EARS=form.earAt,restF=[],M=BONE.map(()=>new Float32Array(12));
function frames(P,head,ears,out){
  const pt=i=>[P[i*3],P[i*3+1],P[i*3+2]],hips=unit(sub(pt(17),pt(13))),shou=unit(sub(pt(9),pt(5)));
  const along=(a,c,side,at=a)=>{const d=sub(c,a),l=hyp(...d),f=[d[0]/l,d[1]/l,d[2]/l],s=unit(add(side,f,-dot(side,f))),u=cross(s,f);return{o:at,f,u,s,l}};
  let ts=hips;
  BONE.forEach(([a,c],i)=>{let m;
    if(a==='head')m={o:pt(4),...head,l:1};
    else if(a==='ear'){const z=i-EAR?1:-1,e=ears[i-EAR],o=add(add(add(pt(4),head.f,-.02*HS),head.u,EARS[0]*HS),head.s,z*EARS[1]*HS),cs=Math.cos(e[0]),sn=Math.sin(e[0])*z,cb=Math.cos(e[1]),sb=Math.sin(e[1]);
      // turned around its own length, and laid back
      let f=add(add([0,0,0],head.f,cs),head.s,sn),s2=add(add([0,0,0],head.s,cs),head.f,-sn),u=head.u;const f2=add(add([0,0,0],f,cb),u,sb),u2=add(add([0,0,0],u,cb),f,-sb);m={o,f:f2,u:u2,s:s2,l:1}}
    else if(a==='paw'){const k=c<13?shou:hips;let fw=unit(cross([0,1,0],k));const s=unit(add(k,fw,-dot(k,fw)));m={o:pt(c),f:fw,u:cross(s,fw),s,l:1}}
    else if(i<3)m=along(pt(a),pt(c),unit(add(hips.map(v=>v*(1-i/2)),shou,i/2)));
    else if(i===3)m=along(pt(3),pt(4),unit(add(shou,head.s)));
    else if(i<TAIL0){const r=along(pt(a),pt(c),a<13?shou:hips);m=r}
    else{m=along(pt(a),pt(c),ts);ts=m.s}
    out[i]=m})}
{const P=new Float64Array(REST.flat()),h0={f:[1,0,0],u:[0,1,0],s:[0,0,1]};frames(P,h0,[[0,0],[0,0]],restF)}
const now=[];
function pose(P,head,ears){frames(P,head,ears,now);now.forEach((m,i)=>{const r=restF[i],k=m.l/r.l,o=M[i];
  // world = o + [f u s] * [rf ru rs]^T * (p - ro), longer or shorter along the bone
  for(let a=0;a<3;a++){const x=m.f[a]*k*r.f[0]+m.u[a]*r.u[0]+m.s[a]*r.s[0],y=m.f[a]*k*r.f[1]+m.u[a]*r.u[1]+m.s[a]*r.s[1],z=m.f[a]*k*r.f[2]+m.u[a]*r.u[2]+m.s[a]*r.s[2];o[a*4]=x;o[a*4+1]=y;o[a*4+2]=z;o[a*4+3]=m.o[a]-x*r.o[0]-y*r.o[1]-z*r.o[2]}})}
const flat=new Float32Array(BONE.length*12);

/* One picture: the animal, its kittens (`v.kits`), and their things. `v`: the
   place in the middle, points per unit, and the face; in a game also where the
   shadows of the game's things fall (`v.shades`, on `v.floor`). `v.sunny`: how
   much of it is in a patch of sun. */
function draw(body,v){
  const W=canvas.width,Hh=canvas.height,tp=.20,cam=[v.x,v.y,2*v.scale/W,2*v.scale/Hh],tilt=[Math.sin(tp),Math.cos(tp)];
  gl.bindFramebuffer(gl.FRAMEBUFFER,fb.f);gl.viewport(0,0,w,h);gl.clearColor(0,0,0,0);gl.clearDepth(1);gl.depthMask(true);gl.clear(gl.COLOR_BUFFER_BIT|gl.DEPTH_BUFFER_BIT);
  for(const p of[shade,hard,fur]){gl.useProgram(p.p);gl.uniform4fv(p.u.V,cam);gl.uniform2fv(p.u.T,tilt)}
  gl.useProgram(shade.p);gl.uniform4fv(shade.u.C,DARK);gl.useProgram(fur.p);gl.uniform1f(fur.u.sunny,v.sunny||0);gl.useProgram(hard.p);gl.uniform1f(hard.u.sunny,0);
  const all=[{body,v,k:1,x:0,y:0},...(v.kits||[])];
  gl.disable(gl.DEPTH_TEST);gl.enable(gl.BLEND);gl.blendFunc(gl.ONE,gl.ONE_MINUS_SRC_ALPHA);for(const a of all)shadow(a);if(v.shades?.length)shades(v.shades,v.floor??v.ground);gl.disable(gl.BLEND);gl.enable(gl.DEPTH_TEST);gl.depthFunc(gl.LEQUAL);
  gl.useProgram(hard.p);gl.uniform1f(hard.u.sunny,v.sunny||0);for(const a of all)animal(a);
  gl.useProgram(hard.p);gl.uniform1f(hard.u.sunny,0);for(const q of v.things||[])if(things[q.name])at(things[q.name],q.f,q.u,q.s,q.o);
  gl.bindFramebuffer(gl.READ_FRAMEBUFFER,fb.f);gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER,null);gl.blitFramebuffer(0,0,w,h,0,0,W,Hh,gl.COLOR_BUFFER_BIT,gl.LINEAR);gl.bindFramebuffer(gl.FRAMEBUFFER,null)}
/* Each paw and the body, softer and fainter the higher they are. */
function shadow({body,v,k,x,y}){const P=body.view||body.x,g=v.ground;if(g<-900)return;gl.useProgram(shade.p);const D=new Float32Array(36);let n=0;
  const blot=(i,r,a)=>{const hh=Math.max(0,P[i*3+1]*k+y-g);D.set([P[i*3]*k+x,P[i*3+2]*k,r*k*(1+hh*.5),a*Math.exp(-hh*1.1)],n++*4)};
  [8,12,16,20].forEach(i=>blot(i,.13,1.1));[0,1,2,3,4].forEach(i=>blot(i,.34,.55));const cx=P[3]*k+x,cz=P[5]*k,r=2.2*k+.3;
  gl.uniform4fv(shade.u.D,D);gl.uniform1f(shade.u.gfl,g);gl.uniform4f(shade.u.W,cx-r,cz-r*.8,cx+r,cz+r*.8);gl.bindVertexArray(quad);gl.drawArrays(gl.TRIANGLE_STRIP,0,4)}
/* Soft shadows of other things on the floor (`v.shades`: x, depth, size, how dark), up to nine. */
function shades(l,g){gl.useProgram(shade.p);const D=new Float32Array(36);let a=1e9,c=-1e9;
  for(let i=0;i<9;i++){const q=l[i]||[0,0,1,0];D.set(q,i*4);if(l[i]){a=Math.min(a,q[0]-q[2]*2.4);c=Math.max(c,q[0]+q[2]*2.4)}} // an empty one is no shadow, and not a zero size
  gl.uniform4fv(shade.u.D,D);gl.uniform1f(shade.u.gfl,g);gl.uniform4f(shade.u.W,a,-1.2,c,1.2);gl.bindVertexArray(quad);gl.drawArrays(gl.TRIANGLE_STRIP,0,4)}
const B12=new Float32Array(12);
function at(m,F,U,S,O,mode=0){for(let a=0;a<3;a++){B12[a*4]=F[a];B12[a*4+1]=U[a];B12[a*4+2]=S[a];B12[a*4+3]=O[a]}gl.uniform4fv(hard.u.B,B12);gl.uniform1i(hard.u.mode,mode);gl.bindVertexArray(m.a);gl.drawElements(gl.TRIANGLES,m.n,gl.UNSIGNED_SHORT,0)}
function animal({body,v,k,x,y}){
  const cy=Math.cos(body.gazeYaw),sY=Math.sin(body.gazeYaw),cp=Math.cos(body.gazePitch),sp=Math.sin(body.gazePitch),P=body.view||body.x;
  let f=[cy*cp,sp,sY*cp],s0=[-sY,0,cy],u;
  // Held, thrown or limp, the head goes with the neck.
  if(v.loose>0){const n=unit([P[12]-P[9],P[13]-P[10],P[14]-P[11]]),sh=unit([P[27]-P[15],P[28]-P[16],P[29]-P[17]]),f2=unit(add(n,cross([0,1,0],sh),.9));f=unit(f.map((t,i)=>mix(t,f2[i],v.loose)));s0=unit(add(s0,f,-dot(s0,f)))}
  u=cross(s0,f);const t=body.headTilt,ct=Math.cos(t),st=Math.sin(t),head={f,s:add(s0.map(q=>q*ct),u,st),u:add(u.map(q=>q*ct),s0,-st)};pose(P,head,v.ears);
  M.forEach((m,i)=>{for(let a=0;a<12;a++)flat[i*12+a]=m[a]*k;flat[i*12+3]+=x;flat[i*12+7]+=y});
  const kit=k<1,skin1=kit?(small??=load(skin(coat,.044))):grown,L=Math.round((v.layers||16)*form.layers);
  gl.useProgram(fur.p);gl.uniform4fv(fur.u.B,flat);gl.uniform1f(fur.u.LN,L);gl.uniform1f(fur.u.big,k);for(const n of['sag','stand','fine','locks'])gl.uniform1f(fur.u[n],form[n]);gl.uniform1f(fur.u.puff,v.puff||0);gl.uniform1f(fur.u.gfl,v.ground);gl.uniform3fv(fur.u.wind,v.wind||[0,0,0]);
  gl.bindVertexArray(skin1.vao);gl.drawElementsInstanced(gl.TRIANGLES,skin1.n,gl.UNSIGNED_INT,0,L);
  gl.useProgram(hard.p);const z=HS*k,o=[P[12]*k+x,P[13]*k+y,P[14]*k],on=(a,b,c)=>add(add(add(o,head.f,a*z),head.u,b*z),head.s,c*z),sc=(q,n)=>q.map(t=>t*n),hf=sc(head.f,z),hu=sc(head.u,z),hs=sc(head.s,z);
  at(nose,hf,hu,hs,o);if(v.mouth<.12)at(lips,hf,hu,hs,o);if(!kit)at(whisk,hf,hu,hs,o);
  if(v.mouth>=.08){const m=v.mouth;at(mouth,sc(hf,.035+.02*m),sc(hu,.020+.065*m),sc(hs,.040+.022*m),on(MOUTH,DY*.6-.112-.035*m,0))}
  gl.uniform3fv(hard.u.ir0,form.iris[0]);gl.uniform3fv(hard.u.ir1,form.iris[1]);
  const R1=.100*form.eye*z*(kit?1.12:1);for(const q of[-1,1]){ // eyes look a little outwards
    const a=.30*q,F=unit(add(add(sc(head.f,Math.cos(a)),head.s,Math.sin(a)),head.u,.06)),S=unit(add(sc(head.s,Math.cos(a)),head.f,-Math.sin(a))),U=cross(S,F);
    gl.uniform4f(hard.u.E,v.look[0],v.look[1],v.pupil,v.lids[q<0?0:1]);gl.uniform4f(hard.u.E2,v.smile||0,q,form.brow,0);gl.uniform3fv(hard.u.lid,coat.lid[q<0?0:1]);
    at(ball,sc(F,R1*.62),sc(U,R1*1.04),sc(S,R1*.98),on(EYE,.012,q*.124),1)}
  if(v.collar){const w0=[P[9]*k+x,P[10]*k+y,P[11]*k],d=unit(sub(o,w0)),S=unit(add(head.s,d,-dot(head.s,d)));gl.uniform3fv(hard.u.lid,v.collar);const n=k*1.22;at(collar,sc(cross(d,S),n),sc(d,n*1.3),sc(S,n),add(w0,sub(o,w0),.22),2)}
  if(v.cap){const c=v.capAt||[0,0,0],F=unit(add(head.f,head.u,-.10+c[1])),S0=unit(add(head.s,head.u,-.16+c[2])),S=unit(add(S0,F,-dot(S0,F))),U=cross(S,F),n=1.02*k;at(cap,sc(F,n),sc(U,n),sc(S,n),on(-.03,.258+c[0],.035))}}
return{size,draw,thing,vertices:s.pos.length/3}};

/* The world's things (`alive.js`, "The world") on a picture of their own, which is
   wherever they are, and is drawn again only when something in it moved. No fur,
   the same light. `v`: the place in the middle and points per unit, as for the
   animal, and from the back to the front: `back`, flat shapes (a sky); `walls`,
   blots on a wall at some depth (shadows, clouds, light); `mid`, flat shapes in
   the world (hills, a beam of sun); `floors`, blots on floors; the `things`; and
   `front`, flat shapes before them all (dust in the light). */
Make.scene=function(canvas){
  const gl=canvas.getContext('webgl2',{alpha:true,premultipliedAlpha:true,antialias:true,depth:true,powerPreference:'low-power'});if(!gl)throw Error('no WebGL 2');
  const hard=program(gl,VS2,FS2),shade=program(gl,VSS,FSS),wall=program(gl,VSW,FSS),flat=program(gl,VSF,FSF),quad=unitQuad(gl),things={},B=new Float32Array(12);
  const fv=gl.createVertexArray(),fb=gl.createBuffer();gl.bindVertexArray(fv);gl.bindBuffer(gl.ARRAY_BUFFER,fb);gl.enableVertexAttribArray(0);gl.vertexAttribPointer(0,3,gl.FLOAT,false,28,0);gl.enableVertexAttribArray(1);gl.vertexAttribPointer(1,4,gl.FLOAT,false,28,12);
  const at=(m,q)=>{for(let a=0;a<3;a++){B[a*4]=q.f[a];B[a*4+1]=q.u[a];B[a*4+2]=q.s[a];B[a*4+3]=q.o[a]}gl.uniform4fv(hard.u.B,B);gl.bindVertexArray(m.a);gl.drawElements(gl.TRIANGLES,m.n,gl.UNSIGNED_SHORT,0)};
  // Flat shapes: per point x, y, z and a colour with its light in it already; a strip or triangles.
  const flats=l=>{gl.useProgram(flat.p);gl.bindVertexArray(fv);gl.bindBuffer(gl.ARRAY_BUFFER,fb);for(const q of l){gl.uniform1i(flat.u.clip,q.clip?1:0);gl.bufferData(gl.ARRAY_BUFFER,q.v,gl.STREAM_DRAW);gl.drawArrays(q.strip?gl.TRIANGLE_STRIP:gl.TRIANGLES,0,q.v.length/7)}};
  function draw(v){const W=canvas.width,H=canvas.height,cam=[v.x,v.y,2*v.scale/W,2*v.scale/H],tilt=[Math.sin(.2),Math.cos(.2)];
    gl.bindFramebuffer(gl.FRAMEBUFFER,null);gl.viewport(0,0,W,H);gl.clearColor(0,0,0,0);gl.clearDepth(1);gl.depthMask(true);gl.clear(gl.COLOR_BUFFER_BIT|gl.DEPTH_BUFFER_BIT);
    for(const p of[hard,shade,wall,flat]){gl.useProgram(p.p);gl.uniform4fv(p.u.V,cam);gl.uniform2fv(p.u.T,tilt)}
    gl.useProgram(hard.p);gl.uniform1f(hard.u.sunny,0);gl.uniform1i(hard.u.mode,0);
    gl.disable(gl.DEPTH_TEST);gl.enable(gl.BLEND);gl.blendFunc(gl.ONE,gl.ONE_MINUS_SRC_ALPHA);
    if(v.back)flats(v.back);for(const q of v.walls||[])blots(gl,wall,quad,q);if(v.mid)flats(v.mid);for(const q of v.floors||[])blots(gl,shade,quad,q);
    gl.disable(gl.BLEND);gl.enable(gl.DEPTH_TEST);gl.depthFunc(gl.LEQUAL);gl.useProgram(hard.p);for(const q of v.things||[])if(things[q.name])at(things[q.name],q);
    if(v.front){gl.disable(gl.DEPTH_TEST);gl.enable(gl.BLEND);flats(v.front);gl.disable(gl.BLEND)}}
  return{size(W,H){canvas.width=W;canvas.height=H},thing(n,make){const m=mesh();make(m,col);things[n]=m.done(gl)},draw,gone:()=>gl.isContextLost()}};
return Make})();
Fur.COATS=['calico','ginger','grey','black','persian'];
