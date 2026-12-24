/* The body: a skeleton with weight, in a world with gravity.

   Nothing here is a recorded movement. Every moment, `plan` works out how the
   animal means to hold itself (posture, steps, gaze), and the muscles pull the
   real body towards that. They pull by shape matching (Müller et al. 2005): the
   plan is laid over the body where it is, so muscles cannot lift or push it by
   themselves. It moves because its paws push against the ground, and it falls
   when they don't.

   World: x to the right, y up, z towards you. One unit is the animal's height at
   the shoulder, about 25 cm, which makes gravity 39. */
const Body=(()=>{
const G=39,DT=1/240;
const clamp=(v,a,b)=>v<a?a:v>b?b:v,mix=(a,b,t)=>a+(b-a)*t,smooth=t=>t*t*(3-2*t),hyp=Math.hypot;
const wrap=a=>{a=(a+Math.PI)%(2*Math.PI);return a<0?a+Math.PI:a-Math.PI};

/* Points of the skeleton: weight and thickness. Legs: left fore, right fore,
   left hind, right hind, each from the body down to the paw. */
const PT=['pelvis','loin','chest','withers','head'];
const LEG=[5,9,13,17],TAIL=21,NT=7,N=TAIL+NT;
const MASS=new Float64Array(N),R=new Float64Array(N);
[[3,.20],[3,.21],[3.2,.22],[2.4,.19],[2.2,.26]].forEach(([m,r],i)=>{MASS[i]=m;R[i]=r});
LEG.forEach(a=>[[.7,.10],[.45,.07],[.25,.06],[.25,.05]].forEach(([m,r],j)=>{MASS[a+j]=m;R[a+j]=r}));
for(let i=0;i<NT;i++){MASS[TAIL+i]=.06;R[TAIL+i]=.05}
const L={upF:.29,loF:.30,paF:.14,upH:.34,loH:.36,paH:.27,tail:.20,neck:.47};

/* Bones that keep their length. */
const BONES=[[0,1],[1,2],[2,3],[3,4],[0,2],[1,3],[2,4]];
LEG.forEach((a,k)=>{const g=k<2?3:0,o=k<2?2:1;BONES.push([a,a+1],[a+1,a+2],[a+2,a+3],[g,a],[o,a])});
BONES.push([5,9],[13,17],[0,TAIL]);for(let i=1;i<NT;i++)BONES.push([TAIL+i-1,TAIL+i]);

/* Postures are ways to hold the body, not pictures of it: the numbers blend
   into each other, and into walking.
     hip, sho   height of hip and shoulder     hx, sx  how far back and forward they are
     arch       back up or down                bend    curl to the side
     roll,pitch the whole trunk                neck    angle up from level
     ff,hf      paws ahead of the shoulder/hip wide    apart
     flat       0 on its toes, 1 on its hocks  tail    angle up; curl: along it; wag: to the side */
const P0={hip:.90,sho:.86,hx:.56,sx:.50,arch:.05,bend:0,roll:0,pitch:0,neck:.85,ff:.06,hf:-.02,fw:.13,hw:.14,flat:0,tail:.55,curl:.28,wag:0,fold:0};
const POSTURE={
  stand:P0,
  low:{...P0,hip:.60,sho:.46,neck:.30,tail:-.05,curl:.02,flat:.25},                                  // stalks
  coil:{...P0,hip:.44,sho:.50,hx:.46,hf:.16,ff:.04,arch:.12,neck:.75,flat:.75,tail:-.1,curl:.05},     // about to jump
  sit:{...P0,hip:.27,sho:.84,hx:.30,sx:.26,arch:.10,neck:1.05,ff:.04,hf:.30,hw:.21,flat:1,tail:-.2,curl:0,wag:.42},
  beg:{...P0,hip:.28,sho:1.0,hx:.24,sx:.06,arch:.06,neck:1.2,ff:.22,hf:.28,hw:.22,flat:1,tail:-.2,curl:0,wag:.3},
  loaf:{...P0,hip:.30,sho:.31,hx:.46,sx:.40,arch:.10,neck:.95,ff:-.02,hf:.22,fw:.11,hw:.19,flat:1,tail:-.2,curl:0,wag:.45,fold:1},
  curl:{...P0,hip:.25,sho:.25,hx:.46,sx:.40,arch:.05,bend:2.3,roll:-.40,neck:-.12,ff:.10,hf:.30,fw:.12,hw:.16,flat:1,tail:-.1,curl:0,wag:.36,fold:1},
  side:{...P0,hip:.20,sho:.21,arch:-.03,roll:-1.2,neck:.25,ff:.42,hf:.34,flat:.5,tail:0,curl:0,wag:.15,fold:1},
  bow:{...P0,hip:.95,sho:.34,hx:.60,sx:.46,arch:-.10,neck:.55,ff:.46,hf:-.06,tail:1.1,curl:.2},       // stretches its front
  long:{...P0,hip:.70,sho:.90,hx:.66,sx:.56,arch:-.07,neck:1.15,ff:.02,hf:-.40,tail:.2,curl:.1},     // and its back
  arched:{...P0,hip:.92,sho:.88,hx:.40,sx:.34,arch:.30,neck:.5,ff:-.04,hf:.04,tail:1.5,curl:-.05},
  fly:{...P0,hip:.78,sho:.78,hx:.62,sx:.58,arch:-.02,neck:.55,ff:.34,hf:-.42,tail:.1,curl:.05},
  fall:{...P0,hip:.74,sho:.74,hx:.50,sx:.46,arch:.14,neck:.6,ff:.12,hf:.06,fw:.20,hw:.20,tail:.9,curl:.1},
  hang:{...P0,hip:.72,sho:.74,hx:.50,sx:.44,arch:.10,pitch:1.15,neck:-.35,ff:.16,hf:.20,tail:-.5,curl:-.35},
};
const KEYS=Object.keys(P0);

/* Four feet: where in the stride each one lifts, by gait. A walk is lateral
   (left hind, left fore, right hind, right fore), a trot goes by diagonals, a
   gallop gathers fore and hind. Cats change over at Froude numbers (v²/g) of
   about 0.5 and 2.5. */
const GAIT={walk:{at:[.25,.75,0,.5],duty:.66,hz:1.25},trot:{at:[.5,0,0,.5],duty:.50,hz:2.3},gallop:{at:[.50,.62,0,.10],duty:.36,hz:3.1}};

return function(){
const x=new Float64Array(N*3),o=new Float64Array(N*3),v=new Float64Array(N*3),q=new Float64Array(N*3),hit=new Uint8Array(N);
const b={x,v,q,N,LEG,TAIL,NT,POSTURE,R,L,time:0,
  at:{x:0,y:0,z:0},yaw:0,              // where it means to be, and to face
  want:{flip:1,speed:0,yaw:0,posture:'stand',gaze:null,nod:0,tilt:0,tail:null,sway:.10,beat:1.1,tense:1,hover:null,reach:[null,null,null,null]},
  pose:{...P0},floors:[],mode:'ground',pin:null,limp:0,energy:0,
  inside:null,                         // walls around it, as of a box it sits in: {x0, x1, z0, z1, top}
  gazeYaw:0,gazePitch:0,headTilt:0,phase:0,speed:0,vy:0,breath:0,impact:0,contacts:0,tiltErr:0};
const pv={};KEYS.forEach(k=>pv[k]=0);
const foot=[0,1,2,3].map(()=>({x:0,y:0,z:0,fx:0,fy:0,fz:0,t:1,T:.2,lift:.1,px:0,py:0,pz:0,r:0}));
const rot=[0,0,0,1];                   // of the body against the plan
let comX=0,comY=0,comZ=0,air=0,launch=null,wantYaw=0,vx=0,vz=0,lean=0,crouch=0,crouchV=0,push=0,firm=1;

const ground=(px,py)=>{let g=-1e3;for(const f of b.floors)if(px>=f.a&&px<=f.b&&f.y<=py+.03&&f.y>g)g=f.y;return g};
b.ground=ground;

/* Two bones from a to c, bent towards (hx,hy,hz); returns the joint between. */
const J=[0,0,0];
function knee(ax,ay,az,cx,cy,cz,l1,l2,hx,hy,hz){
  let dx=cx-ax,dy=cy-ay,dz=cz-az,d=hyp(dx,dy,dz)||1e-6;const D=clamp(d,Math.abs(l1-l2)+.01,(l1+l2)*.998);
  dx/=d;dy/=d;dz/=d;const a=(l1*l1-l2*l2+D*D)/(2*D),h=Math.sqrt(Math.max(0,l1*l1-a*a)),k=hx*dx+hy*dy+hz*dz;
  hx-=k*dx;hy-=k*dy;hz-=k*dz;const n=hyp(hx,hy,hz)||1;
  J[0]=ax+dx*a+hx/n*h;J[1]=ay+dy*a+hy/n*h;J[2]=az+dz*a+hz/n*h;return D/d}

const set=(i,a,c,d)=>{q[i*3]=a;q[i*3+1]=b.mode==='ground'?Math.max(c,b.at.y+R[i]):c;q[i*3+2]=d};
const W=[0,0,0];
/* From the animal's own directions (forward, up, right) to the world. */
function local(f,u,s){
  const p=b.pose,c=p.bend;
  if(Math.abs(c)>1e-3){const a=c*f;s+=0;const ff=Math.sin(a)/c-s*Math.sin(a),ss=(1-Math.cos(a))/c+s*Math.cos(a);f=ff;s=ss}
  const cr=Math.cos(p.roll),sr=Math.sin(p.roll),h=.5*(p.hip+p.sho)*.55;let uu=u-h;const u2=uu*cr-s*sr,s2=uu*sr+s*cr;uu=u2;s=s2;
  const cp=Math.cos(p.pitch),sp=Math.sin(p.pitch),f2=f*cp-uu*sp,u3=f*sp+uu*cp;
  const cy=Math.cos(b.yaw),sy=Math.sin(b.yaw);
  W[0]=b.at.x+f2*cy-s*sy;W[1]=b.at.y+u3+h;W[2]=b.at.z+f2*sy+s*cy;return W}

/* Where a paw would like to stand. */
function home(i,out){
  const p=b.pose,fore=i<2,side=i%2?1:-1,f=fore?p.sx+p.ff:-p.hx+p.hf,s=side*(fore?p.fw:p.hw);
  const c=p.fold?p.bend:0,keep=p.bend,kr=p.roll;p.bend=c;if(!p.fold&&b.mode==='ground')p.roll=0;local(f,.0,s);p.bend=keep;p.roll=kr;out.x=W[0];out.y=W[1];out.z=W[2]}
const H={x:0,y:0,z:0};

function steps(dt){
  const speed=b.speed,fr=speed*speed/G,run=b.mode==='ground';
  // It changes gait a little past the speed where it pays, so it doesn't waver between two.
  const g=b.gait,lo=g==='trot'||g==='gallop'?.38:.62,hi=g==='gallop'?2.2:3;
  const a=fr<lo?GAIT.walk:fr<hi?GAIT.trot:GAIT.gallop;b.gait=speed<.25?'stand':a===GAIT.walk?'walk':a===GAIT.trot?'trot':'gallop';
  const moving=speed>.25,hz=moving?a.hz*clamp(Math.sqrt(speed/(a===GAIT.walk?2.2:a===GAIT.trot?6:13)),.55,1.35):0;
  b.phase=(b.phase+hz*dt)%1;b.hz=hz;
  let busy=0;for(const f of foot)if(f.t<1)busy++;
  foot.forEach((f,i)=>{
    home(i,H);
    if(!run){f.t=1;f.x=H.x;f.y=H.y;f.z=H.z;return}
    const gy=ground(H.x,b.at.y+.5),put=gy<b.at.y-1.5?b.at.y:gy;
    if(moving){
      /* The gait says when a paw lifts; once up, it finishes its step on its own
         clock, whatever the gait does meanwhile. Nothing snaps. */
      const u=(b.phase-a.at[i]+1)%1,sw=1-a.duty,stance=a.duty/hz;
      if(f.t>=1&&u<sw*.5){f.t=0;f.T=Math.max(.07,(sw-u)/hz);f.fx=f.x;f.fy=f.y;f.fz=f.z;f.lift=mix(.10,.24,clamp(fr/3,0,1))}
      if(f.t<1){f.t=Math.min(1,f.t+dt/f.T);const left=(1-f.t)*f.T+stance*.5;f.tx=H.x+vx*left;f.tz=H.z+vz*left;f.ty=put; // aims at where the hip will be in the middle of the next stance
        if(f.t>=1){f.x=f.tx;f.z=f.tz;f.y=ground(f.x,b.at.y+.5);if(f.y<b.at.y-1.5)f.y=b.at.y}}}
    else{
      const d=hyp(H.x-f.x,H.z-f.z),fold=b.pose.fold>.5;
      if(f.t>=1&&d>(fold?.10:.07)&&(busy<(fold||b.hurry?2:1)||d>.5)){f.t=0;f.T=clamp(.13+d*.16,.14,.30);f.fx=f.x;f.fy=f.y;f.fz=f.z;f.lift=clamp(d*.4,.03,.12);busy++}
      if(f.t<1){f.tx=H.x;f.tz=H.z;f.ty=put;f.t=Math.min(1,f.t+dt/f.T);if(f.t>=1){f.x=H.x;f.z=H.z;f.y=put}}}
  })}

function plan(dt){
  const w=b.want,p=b.pose,to=POSTURE[w.posture]||P0;
  // Holding itself differently takes time: each number is a weight on a spring.
  const s=b.mode==='air'?22:b.hurry?20:11;
  for(const k of KEYS){let t=to[k];if(k==='roll'||k==='bend'||k==='wag')t*=w.flip;if(k==='tail'&&w.tail!=null&&w.posture!=='sit'&&w.posture!=='loaf'&&w.posture!=='curl')t=w.tail;
    if(k==='bend'&&!to.fold)t+=clamp(wrap(wantYaw-b.yaw)*.55+b.lookBend,-.8,.8);
    if(k==='pitch')t=to.pitch+(b.mode==='air'?b.airPitch:0);
    pv[k]+=((t-p[k])*s*s-2*s*pv[k])*dt;p[k]+=pv[k]*dt}
  const run=b.gait,ph=b.phase*2*Math.PI,k=clamp(b.speed/8,0,1.4);
  b.breath+=dt*(1.6+b.energy*5+(w.posture==='curl'||w.posture==='side'?-.5:0));
  // Legs give under a landing, and push back.
  crouchV+=(-crouch*380-crouchV*36)*dt;crouch+=crouchV*dt;
  let hip=p.hip+crouch,sho=p.sho+crouch*1.1,arch=p.arch+.012*Math.sin(b.breath*2*Math.PI*.35),hx=p.hx,sx=p.sx;
  if(run==='walk'){hip+=.018*Math.cos(2*ph);sho+=.018*Math.cos(2*ph+1.6)}
  else if(run==='trot'){const h=.045*Math.cos(2*ph+.6);hip+=h;sho+=h}
  else if(run==='gallop'){ // the back opens and folds: this is where a cat's speed comes from
    const g=Math.cos(ph-.9);arch+=.13*g-.02;hx-=.10*g;sx-=.08*g;hip+=.08*Math.sin(ph-.3);sho+=.08*Math.sin(ph+2.2)}
  const set3=(i,f,u,s2)=>{local(f,u,s2);set(i,W[0],W[1],W[2])};
  const sway=run==='walk'?.022*Math.sin(ph):0;
  set3(0,-hx,hip,sway);set3(1,mix(-hx,sx,.34),mix(hip,sho,.34)+arch,0);set3(2,mix(-hx,sx,.70),mix(hip,sho,.70)+arch*.75-.02,0);set3(3,sx,sho,-sway);
  // Head: the neck carries it towards what it looks at, steadier than the body.
  const look=b.gazePitch,na=p.neck+clamp(look,-1,.8)*.45+w.nod,nl=L.neck*(1-.12*Math.abs(p.bend)/2.3);
  const side=Math.sin(clamp(wrap(b.gazeYaw-b.yaw),-1.3,1.3))*.12;
  set3(4,sx+Math.cos(na)*nl,sho+Math.sin(na)*nl+(run==='walk'?.012*Math.cos(2*ph):0),side);
  // Legs.
  for(let i=0;i<4;i++){
    const f=foot[i],fore=i<2,si=i%2?1:-1,a=LEG[i],top=fore?3:0;
    set3(a,(fore?sx-.02:-hx+.02),(fore?sho-.14:hip-.10),si*(fore?.125:.13));
    const ax=q[a*3],ay=q[a*3+1],az=q[a*3+2];
    let fx=f.x,fy=f.y,fz=f.z,sw=0;
    if(f.t<1){const u=smooth(f.t);sw=Math.sin(Math.PI*f.t);fx=mix(f.fx,f.tx,u);fz=mix(f.fz,f.tz,u);fy=mix(f.fy,f.ty,u)+sw*f.lift+(b.speed>.25?0:sw*Math.max(0,f.ty-f.fy)*.3)}
    const re=w.reach[i];f.r+=((re?1:0)-f.r)*Math.min(1,dt*16);if(re){f.hx=re[0];f.hy=re[1];f.hz=re[2]}
    if(f.r>.002&&f.hx!=null){fx=mix(fx,f.hx,f.r);fy=mix(fy,f.hy,f.r);fz=mix(fz,f.hz,f.r)}
    fy+=R[a+3];
    const cy=Math.cos(b.yaw),sy=Math.sin(b.yaw),back=(fx-ax)*cy+(fz-az)*sy; // paw ahead of the joint
    // The last bone: upright under the wrist; leaning forward over the hock, or flat.
    const up=ay-fy,fl=fore?0:p.flat,ang=fore?clamp(.10+back*-.5+sw*1.1,-.6,1.5)+f.r*.1:mix(clamp(.42-back*.75+sw*.5,-.2,1.4),1.42,fl),pl=fore?L.paF:L.paH;
    let jx=fx-Math.sin(ang)*pl*cy,jy=fy+Math.cos(ang)*pl,jz=fz-Math.sin(ang)*pl*sy;
    if(f.r>.3&&fore){const d=hyp(ax-fx,ay-fy,az-fz)||1;jx=mix(jx,fx+(ax-fx)/d*pl,f.r);jy=mix(jy,fy+(ay-fy)/d*pl-.03,f.r);jz=mix(jz,fz+(az-fz)/d*pl,f.r)}
    const l1=fore?L.upF:L.upH,l2=fore?L.loF:L.loH,kd=fore?-1:1,out=p.fold*.35+(p.flat>.6&&!fore?.45:0);
    const r=knee(ax,ay,az,jx,jy,jz,l1,l2,kd*cy-si*out*sy,fore?-.15-f.r*.5:.25,kd*sy+si*out*cy);
    if(r<1){const kx=(jx-ax)*(1-r),ky=(jy-ay)*(1-r),kz=(jz-az)*(1-r);jx-=kx;jy-=ky;jz-=kz;fx-=kx;fy-=ky;fz-=kz} // out of reach: the paw leaves the ground
    set(a+1,J[0],J[1],J[2]);set(a+2,jx,jy,jz);set(a+3,fx,fy,fz);
  }
  // Tail: balance and mood. The bones after the first only follow.
  let ta=p.tail+lean*.2,tw=0,tf=-hx-.13,tu=hip+.02,ts=0;const be=b.time*w.beat*2*Math.PI;
  for(let i=0;i<NT;i++){
    set3(TAIL+i,tf,Math.max(tu,-hip*0+.05),ts);
    ta+=p.curl*(i<3?.5:1.25)*(p.tail<0&&!p.wag?-.3:1);tw+=p.wag+w.sway*Math.sin(be-i*.75)*(.35+i*.22);
    tf-=L.tail*Math.cos(ta)*Math.cos(tw);tu+=L.tail*Math.sin(ta);ts+=L.tail*Math.cos(ta)*Math.sin(tw)}
}

/* The turn that lays the plan over the body best (Müller et al. 2016). */
const g=new Float64Array(N*3);
function match(k,kTail,right,dt){
  let m=0,cx=0,cy=0,cz=0,px=0,py=0,pz=0;
  for(let i=0;i<TAIL;i++){const w=MASS[i],j=i*3;m+=w;cx+=w*x[j];cy+=w*x[j+1];cz+=w*x[j+2];px+=w*q[j];py+=w*q[j+1];pz+=w*q[j+2]}
  cx/=m;cy/=m;cz/=m;px/=m;py/=m;pz/=m;comX=cx;comY=cy;comZ=cz;
  let a00=0,a01=0,a02=0,a10=0,a11=0,a12=0,a20=0,a21=0,a22=0;
  for(let i=0;i<TAIL;i++){const w=MASS[i],j=i*3,ax=x[j]-cx,ay=x[j+1]-cy,az=x[j+2]-cz,bx=q[j]-px,by=q[j+1]-py,bz=q[j+2]-pz;
    a00+=w*ax*bx;a01+=w*ax*by;a02+=w*ax*bz;a10+=w*ay*bx;a11+=w*ay*by;a12+=w*ay*bz;a20+=w*az*bx;a21+=w*az*by;a22+=w*az*bz}
  let M;
  for(let n=0;n<6;n++){
    M=mat(rot);const[r00,r01,r02,r10,r11,r12,r20,r21,r22]=M;
    let ox=r10*a20-r20*a10+r11*a21-r21*a11+r12*a22-r22*a12,oy=r20*a00-r00*a20+r21*a01-r01*a21+r22*a02-r02*a22,oz=r00*a10-r10*a00+r01*a11-r11*a01+r02*a12-r12*a02;
    const d=1/(Math.abs(r00*a00+r10*a10+r20*a20+r01*a01+r11*a11+r21*a21+r02*a02+r12*a12+r22*a22)+1e-9);ox*=d;oy*=d;oz*=d;
    const l=hyp(ox,oy,oz);if(l<1e-7)break;turn(rot,ox/l,oy/l,oz/l,l)}
  /* Balance: it feels which way is up. On its feet this is the small work of the
     ankles; in the air it is how a cat turns over, by bending and twisting with
     no push from anything. `right` is how fast, in radians a second. */
  M=mat(rot);let ux=M[1],uy=M[4],uz=M[7];const tip=Math.acos(clamp(uy,-1,1));b.tip=tip;
  if(right>0&&tip>1e-4){let ax=-uz,az=ux;let l=hyp(ax,az);if(l<1e-5){ax=Math.cos(b.yaw);az=Math.sin(b.yaw);l=1}
    turn(rot,ax/l,0,az/l,Math.min(tip*.5,right*dt*Math.min(1,tip*4)))}
  if(b.pin)turn(rot,0,1,0,-clamp(wrap(b.want.yaw-b.yaw),-1,1)*2.5*dt);
  M=mat(rot);const[r00,r01,r02,r10,r11,r12,r20,r21,r22]=M;
  for(let i=0;i<N;i++){const j=i*3,bx=q[j]-px,by=q[j+1]-py,bz=q[j+2]-pz;
    g[j]=cx+r00*bx+r01*by+r02*bz;g[j+1]=cy+r10*bx+r11*by+r12*bz;g[j+2]=cz+r20*bx+r21*by+r22*bz}
  let nx=0,ny=0,nz=0;
  for(let i=0;i<N;i++){const j=i*3,kk=i<TAIL?k:i===TAIL?k:kTail*(1-.5*(i-TAIL)/NT),w=MASS[i];
    const dx=(g[j]-x[j])*kk,dy=(g[j+1]-x[j+1])*kk,dz=(g[j+2]-x[j+2])*kk;x[j]+=dx;x[j+1]+=dy;x[j+2]+=dz;if(i<TAIL){nx+=w*dx;ny+=w*dy;nz+=w*dz}}
  nx/=m;ny/=m;nz/=m;for(let i=0;i<TAIL;i++){const j=i*3;x[j]-=nx;x[j+1]-=ny;x[j+2]-=nz}
  return{ex:cx-px,ey:cy-py,ez:cz-pz,yaw:Math.atan2(r20-r02,r00+r22)}}
function mat([a,c,d,w]){return[1-2*(c*c+d*d),2*(a*c-w*d),2*(a*d+w*c),2*(a*c+w*d),1-2*(a*a+d*d),2*(c*d-w*a),2*(a*d-w*c),2*(c*d+w*a),1-2*(a*a+c*c)]}
function turn(r,ax,ay,az,t){const s=Math.sin(t/2),w=Math.cos(t/2),a=ax*s,c=ay*s,d=az*s,[e,f,h,k]=r;
  r[0]=w*e+a*k+c*h-d*f;r[1]=w*f+c*k+d*e-a*h;r[2]=w*h+d*k+a*f-c*e;r[3]=w*k-a*e-c*f-d*h;const l=hyp(...r);for(let i=0;i<4;i++)r[i]/=l}

b.lookBend=0;b.airPitch=0;

/* One moment of 1/240 second. */
function tick(dt){
  b.time+=dt;const w=b.want;
  // What it means to do about speed and direction.
  const turning=Math.abs(wrap(w.yaw-b.yaw)),vt=b.mode==='ground'?w.speed*(turning>1.2?.15:1-.5*clamp(turning,0,1)):0;
  const acc=w.speed>b.speed?14:22;b.speed+=clamp(vt-b.speed,-acc*dt,acc*dt);
  lean+=((vt-b.speed)*.1-lean)*dt*6;
  wantYaw=w.yaw;const rate=b.mode==='ground'?mix(3.2,6,clamp(b.speed/8,0,1)):0,dy=clamp(wrap(w.yaw-b.yaw)*6,-rate,rate);b.yaw+=dy*dt;
  const keep=b.mode==='ground'&&!b.free?clamp(-b.at.z*3,-.6,.6)*clamp(b.speed,0,1):0; // along the screen, not towards it
  // It leans into it until it really goes as fast as it means to.
  const ahead=b.mode==='ground'?(v[6]*MASS[2]+v[0]*MASS[0]+v[9]*MASS[3])/(MASS[2]+MASS[0]+MASS[3])*Math.cos(b.yaw)+(v[8]*Math.sin(b.yaw)):b.speed;push=clamp(push+(b.speed-ahead)*dt*1.2,0,b.speed*.7);
  const go=b.speed+push;vx=Math.cos(b.yaw)*go;vz=Math.sin(b.yaw)*go*.25+keep;
  if(b.mode==='ground'){b.at.x+=vx*dt;b.at.z+=vz*dt}
  // Gaze.
  let gy=b.yaw,gp=0;if(w.gaze){const hx=x[12],hy=x[13],hz=x[14],dx=w.gaze[0]-hx,dyy=w.gaze[1]-hy,dz=w.gaze[2]-hz;gy=Math.atan2(dz,dx);gp=Math.atan2(dyy,hyp(dx,dz))}
  const off=wrap(gy-b.yaw),lim=1.45;if(Math.abs(off)>2.4)gy=b.yaw+Math.sign(off)*.9;else gy=b.yaw+clamp(off,-lim,lim);
  b.lookBend=clamp(wrap(gy-b.yaw),-1.4,1.4)*.10;
  const gk=1-Math.exp(-dt*(w.quick?22:10));b.gazeYaw=b.yaw+mix(clamp(wrap(b.gazeYaw-b.yaw),-1.6,1.6),wrap(gy-b.yaw),gk);b.gazePitch=mix(b.gazePitch,clamp(gp,-1,.9),gk);
  b.headTilt=mix(b.headTilt,w.tilt,1-Math.exp(-dt*9));
  steps(dt);plan(dt);

  /* The world acts. */
  if(b.mode==='ground'&&!launch){let m=0,c=0;for(let i=0;i<5;i++){m+=MASS[i];c+=MASS[i]*v[i*3+1]}c/=m;const top=2.1;if(c>top)for(let i=0;i<TAIL;i++)v[i*3+1]-=(c-top)*.5} // no more bounce than it needs: it runs low, and a landing does not throw it up again
  if(launch){ // legs unfold: the push goes through the paws, over as long as they touch
    launch.t+=dt;const k=dt/Math.max(dt,launch.T-launch.t+dt);let m=0,a=0,c=0,d=0;for(let i=0;i<TAIL;i++){m+=MASS[i];a+=MASS[i]*v[i*3];c+=MASS[i]*v[i*3+1];d+=MASS[i]*v[i*3+2]}
    const past=Math.max(0,launch.t-launch.T);a=(launch.x-a/m)*k;c=(launch.y-G*past-c/m)*k+G*dt;d=(launch.z-d/m)*k;for(let i=0;i<N;i++){v[i*3]+=a;v[i*3+1]+=c;v[i*3+2]+=d}
    if(launch.t>=launch.T-1e-9&&b.mode!=='air'){b.mode='air';air=0}
    if(launch.t>launch.T+.09)launch=null}
  const drag=b.pin?3.2:b.mode==='air'?.05:.4;
  for(let i=0;i<N;i++){const j=i*3;v[j+1]-=G*dt;const d=1-(i>=TAIL?2.5:drag)*dt;v[j]*=d;v[j+1]*=d;v[j+2]*=d;
    o[j]=x[j];o[j+1]=x[j+1];o[j+2]=x[j+2];x[j]+=v[j]*dt;x[j+1]+=v[j+1]*dt;x[j+2]+=v[j+2]*dt}
  b.limp=Math.max(0,b.limp-dt);const held=!!b.pin,soft=b.limp>0;
  firm=Math.min(1,firm+dt*2.4);const k=held?.11:soft?.02:b.mode==='air'?.22:mix(.07,.45,firm*firm),right=held?4:soft?0:b.mode==='air'?(air>.10?11:0):6;
  const fit=match(k*w.tense,held?.02:.035,right,dt);
  if(b.pin){const j=9,s=.35;x[j]+=(b.pin[0]-x[j])*s;x[j+1]+=(b.pin[1]-x[j+1])*s;x[j+2]+=(b.pin[2]-x[j+2])*s}
  for(let n=0;n<(held||soft?6:3);n++)for(const[a,c]of BONES){
    const i=a*3,j=c*3,l=hyp(q[i]-q[j],q[i+1]-q[j+1],q[i+2]-q[j+2]),dx=x[j]-x[i],dy2=x[j+1]-x[i+1],dz=x[j+2]-x[i+2],d=hyp(dx,dy2,dz)||1e-6,wa=1/MASS[a],wc=1/MASS[c],e=(d-l)/d/(wa+wc)*.8;
    x[i]+=dx*e*wa;x[i+1]+=dy2*e*wa;x[i+2]+=dz*e*wa;x[j]-=dx*e*wc;x[j+1]-=dy2*e*wc;x[j+2]-=dz*e*wc}
  // Ground: a paw that stands holds on, anything else slides a little.
  let down=0,paws=0,hard=0;
  for(let i=0;i<N;i++){const j=i*3,gy2=ground(x[j],o[j+1]+.02)+R[i];const was=hit[i];hit[i]=0;
    if(x[j+1]<gy2&&!(x[j+1]>o[j+1]&&!was&&o[j+1]<gy2-.02)){ // on the way up it passes a ledge, coming down it lands on it
      if(!was&&o[j+1]<gy2-.02)o[j+1]=gy2;
      const deep=gy2-x[j+1],leg=i>=5&&i<TAIL&&(i-5)%4===3?(i-5)>>2:-1;hard=Math.max(hard,(o[j+1]-x[j+1])/dt);
      x[j+1]=gy2;hit[i]=1;if(i<TAIL)down++;
      const dx=x[j]-o[j],dz=x[j+2]-o[j+2],d=hyp(dx,dz);let hold=leg>=0&&foot[leg].t>=1&&!soft?1:Math.min(1,(.7*deep+(b.speed<.25?.0012:0))/(d||1));if(leg>=0)paws++;
      x[j]-=dx*hold;x[j+2]-=dz*hold}
    if(b.walls&&i<5){if(x[j]<b.walls[0]+R[i]){x[j]=b.walls[0]+R[i];v[j]=Math.abs(v[j])*.4}else if(x[j]>b.walls[1]-R[i]){x[j]=b.walls[1]-R[i];v[j]=-Math.abs(v[j])*.4}}
    if(b.inside&&x[j+1]<b.inside.top){const s=b.inside,r=i>=TAIL?R[i]+.06:R[i]*.7;x[j]=clamp(x[j],s.x0+r,s.x1-r);x[j+2]=clamp(x[j+2],s.z0+r,s.z1-r)}} // in a box: what is below its rim stays in it, tail and all, its fur too
  let e=0;for(let i=0;i<N;i++){const j=i*3;v[j]=(x[j]-o[j])/dt;v[j+1]=(x[j+1]-o[j+1])/dt;v[j+2]=(x[j+2]-o[j+2])/dt;const s=hyp(v[j],v[j+1],v[j+2]),max=60;if(s>max){v[j]*=max/s;v[j+1]*=max/s;v[j+2]*=max/s}
    if(i<TAIL)e+=s}
  b.motion=e/TAIL;b.contacts=down;b.paws=paws;

  /* And it feels what came of it: the plan goes on from where the body is. */
  if(b.mode==='ground'&&!held&&!soft){
    // Standing still it keeps its place; pushed away, it goes on from there.
    const go=b.speed>.2||hyp(fit.ex,fit.ez)>.22||Math.abs(fit.yaw)>.35?.06:0;b.at.x+=fit.ex*go;b.at.z+=fit.ez*go;b.yaw+=fit.yaw*go;
    foot.forEach((f,i)=>{if(f.t<1||f.r>.1)return;const j=(LEG[i]+3)*3;f.x+=(x[j]-f.x)*go*.7;f.z+=(x[j+2]-f.z)*go*.7});
    turnPlan(fit.yaw*go);
    // The floor under its body, even one above where it thought it stood: after a
    // missed landing the body can rest on a window its steady path never reached.
    const gy3=ground(b.at.x,Math.max(b.at.y+.6,comY+.1));b.at.y+=clamp((gy3<b.at.y-1?b.at.y:gy3)-b.at.y,-6*dt,6*dt);
    if(!down){air+=dt;if(air>(b.speed>3?.34:.16)){b.mode='air'}}else air=0;
    if(gy3<b.at.y-.4&&paws<3&&!down)b.mode='air';
  }else{
    b.at.x+=fit.ex;b.at.z+=fit.ez;b.at.y+=fit.ey;b.yaw+=fit.yaw;turnPlan(fit.yaw);
    let cvx=0,cvy=0,m=0;for(let i=0;i<5;i++){cvx+=MASS[i]*v[i*3];cvy+=MASS[i]*v[i*3+1];m+=MASS[i]}cvx/=m;cvy/=m;b.vx=cvx;b.vy=cvy;
    air+=dt;
    if(b.mode==='air'){b.airPitch=clamp(cvy/Math.max(4,Math.abs(cvx)+3)*.5,-.5,.6);
      if(down&&!launch&&cvy<3&&air>.06){b.impact=b.fell??0;land(Math.max(0,-(b.lastVy??0)))}}
    else if(soft&&b.limp<=dt)recover();
    b.lastVy=cvy}
  b.energy+=((clamp(b.speed/12,0,1)+(b.mode==='air'?.5:0))-b.energy)*dt*.5;
}
function turnPlan(a){if(a)turn(rot,0,1,0,a)}
// It stands where its paws are: the middle of it can hang over the end of a narrow floor.
function stand(){let gy=ground(b.at.x,comY+.1);for(const k of LEG){const j=(k+3)*3,g=ground(x[j],x[j+1]+.1);if(g>gy&&g<=comY+.1)gy=g}b.at.y=gy>-900?gy:0;foot.forEach((f,i)=>{const j=(LEG[i]+3)*3;f.x=x[j];f.z=x[j+2];f.y=b.at.y;f.t=1})}
function land(speed){b.mode='ground';air=0;stand();b.impact=speed;b.speed=Math.abs(b.vx||0)*(b.want.speed>3?.95:.4);crouchV=-clamp(speed*.30,0,7);if(b.speed<3)firm=clamp(1-speed*.06,.15,1);b.onland?.(speed)}
function recover(){b.mode='ground';air=0;crouch=-.25;crouchV=0;firm=0;b.speed=0;stand();b.onup?.()}

/* What is drawn: the body, without the jolts. Every footfall jolts it for a
   moment; a cat keeps its head steady while it moves, and a picture that shakes
   makes people feel ill. So each point's place relative to where the animal is
   going is smoothed, most at the head, not at all at a paw on the ground (it
   would slide). The steady path itself is not smoothed: nothing lags behind. */
const view=new Float64Array(N*3),off=new Float64Array(N*3),SMOOTH=new Float64Array(N);
for(let i=0;i<N;i++)SMOOTH[i]=i===4?.07:i<5?.045:i>=TAIL?.03:(i-5)%4===3?0:(i-5)%4===0?.035:.02;
let fresh=true;
function steady(dt){const ax=b.at.x,ay=b.at.y,az=b.at.z;
  for(let i=0;i<N;i++){const j=i*3,t=SMOOTH[i],k=fresh||!t||b.mode==='held'?1:1-Math.exp(-dt/t);
    for(let a=0;a<3;a++){const o=x[j+a]-(a===0?ax:a===1?ay:az);off[j+a]+=(o-off[j+a])*k;view[j+a]=off[j+a]+(a===0?ax:a===1?ay:az)}}
  // A paw in the air is smoothed with its leg; one standing is exactly where it stands.
  fresh=false}
b.view=view;
b.step=function(dt){const before=[b.at.x,b.at.y,b.at.z];for(let n=Math.min(24,Math.max(1,Math.round(dt/DT)));n--;)tick(DT);
  // A jump of the steady path (a correction, a ride on a moving window) moves the smoothed parts with it.
  const jx=b.at.x-before[0],jy=b.at.y-before[1],jz=b.at.z-before[2];if(Math.hypot(jx,jy,jz)>.5)fresh=true;steady(dt)};
/* Jump so that its middle lands on (tx, ty), at depth tz: back on the line it
   walks along, unless it means to go in behind it (into a box). */
b.leap=function(tx,ty,over=.5,tz=0){
  const h=Math.max(ty-b.at.y,0)+over,up=Math.sqrt(2*G*h),t=up/G+Math.sqrt(2*Math.max(h-(ty-b.at.y),.02)/G);
  launch={x:(tx-b.at.x)/t,y:up,z:(tz-b.at.z)/t,t:0,T:.085};crouch=0;return t};
/* A jump cut short, as when a key is let go early: what still rises rises no
   faster than `up`. And down faster than it would fall. Only a game asks for
   these; a cat can do neither. */
b.cut=function(up){if(launch){if(launch.t<launch.T)launch.y=Math.min(launch.y,up);else launch=null}for(let i=0;i<N;i++)if(v[i*3+1]>up)v[i*3+1]=up};
b.dive=function(d){if(!b.flying())return;launch=null;for(let i=0;i<N;i++)v[i*3+1]=Math.min(v[i*3+1],0)-d};
/* The whole of it somewhere else, as it is: moving, stepping, smoothed. */
b.shift=function(dx,dy=0){b.at.x+=dx;b.at.y+=dy;for(let i=0;i<N;i++){x[i*3]+=dx;x[i*3+1]+=dy}
  for(const f of foot){f.x+=dx;f.y+=dy;f.fx+=dx;f.fy+=dy;if(f.tx!=null){f.tx+=dx;f.ty+=dy}if(f.hx!=null){f.hx+=dx;f.hy+=dy}}};
b.grab=function(p){b.pin=p;b.mode='held';launch=null;b.limp=0};
b.release=function(px,py){b.pin=null;b.mode='air';air=0;for(let i=0;i<N;i++){v[i*3]=px+(v[i*3]-px)*.35;v[i*3+1]=py+(v[i*3+1]-py)*.35}};
b.collapse=t=>{b.limp=t};
b.put=function(px,py,yaw){fresh=true;b.at={x:px,y:py,z:0};b.yaw=b.gazeYaw=b.want.yaw=yaw;Object.assign(b.pose,POSTURE[b.want.posture]);KEYS.forEach(k=>pv[k]=0);b.mode='ground';b.speed=0;b.pin=null;launch=null;rot.splice(0,4,0,0,0,1);
  foot.forEach((f,i)=>{home(i,H);f.x=H.x;f.z=H.z;f.y=py;f.t=1;f.r=0});plan(DT);x.set(q);v.fill(0);steady(0)};
b.impulse=function(i,a,c,d){v[i*3]+=a;v[i*3+1]+=c;v[i*3+2]+=d};
b.feet=foot;b.com=()=>[comX,comY,comZ];b.up=()=>mat(rot)[4];b.rot=rot;
b.flying=()=>b.mode==='air'||!!launch;
return b}})();
if(typeof module!=='undefined')module.exports=Body;
