/* What it does with its body (`body.js`), and what shows on its face.

   A deed is a small program that says what it wants: go there, hold yourself
   like this, look at that, put this paw there. The body works out how, so a deed
   can be broken off at any moment and the next one starts from wherever it is.
   What it feels like doing comes from a few needs that rise and fall (`feel`).

   Places are in the body's own units here; `S` is how many points one unit has. */
const Alive=host=>{
const clamp=(v,a,b)=>Math.max(a,Math.min(b,v)),mix=(a,b,t)=>a+(b-a)*t,some=(a,b)=>a+Math.random()*(b-a),pick=l=>l[Math.random()*l.length|0],hyp=Math.hypot,PI=Math.PI;
const CALM=matchMedia('(prefers-reduced-motion: reduce)').matches,AWAY=120;
const b=Body(),w=b.want,made=[],thing=(n,f)=>{made.push([n,f]);fur.thing(n,f);scene?.thing(n,f)};let fur=Fur(host.canvas,host.kind),lost=false;
// The world's own picture (`Fur.scene`), for what comes onto the screen; without it, that stays away.
let scene=null,sceneLost=false;const sceneUp=()=>{try{scene=host.world?Fur.scene(host.world):null;made.forEach(([n,f])=>scene?.thing(n,f))}catch(e){scene=null;host.fault?.('the world has no picture: '+(e?.message||e))}};sceneUp();
host.world?.addEventListener('webglcontextlost',e=>{e.preventDefault();sceneLost=true});
host.world?.addEventListener('webglcontextrestored',()=>{sceneLost=false;sceneUp();sceneR=null;wake()});
/* The system can take the picture's drawing away (after sleep, a change of graphics
   card, or when it needs the memory). Without this the animal would vanish for good
   and leave only what floats over it. It asks for it back and builds it again. */
host.canvas.addEventListener('webglcontextlost',e=>{e.preventDefault();lost=true;setTimeout(()=>{if(lost)location.reload()},5000)}); // not given back: the page starts again, and finds its soul and its place
host.canvas.addEventListener('webglcontextrestored',()=>{try{const c=host.canvas;fur=Fur(c,host.kind);made.forEach(([n,f])=>fur.thing(n,f));fur.size(c.width,c.height);lost=false;wake()}catch(e){reportError?.(e)}});
let S=65,scr={x:0,y:0,w:1440,h:900},wins=[],now=0,placed=false,roam=true;
const mouse={x:-1e5,y:-1e5,at:-1e3,v:0,play:0};
const feel={rest:.2,play:.4,groom:.2,look:.5,love:.5}; // needs, 0 to 1
const face={ears:[[.3,0],[.3,0]],pupil:.6,lids:[1,1],smile:0,mouth:0,puff:0,look:[0,0]},to={ear:[.3,0],pupil:.6,lid:1,smile:0,mouth:0,puff:0};
let blink=2,wink=0,slow=0,deed=null,name='',then=null,calmTo=0,work=null,asleep=false,loose=0,hatV=[0,0,0],hat=[0,0,0],things=[],ball=null,laptop=null,aim=null,watchIt=null; // what a deed looks at; else what moves
let steps=[],flight=null,game=null,cam=0; // steps out of the wall; a game, and how far the world went by in it
const clock=host.clock||(()=>performance.now()/1000);

/* The world: the bottom of the screen, the top edges of the windows on it, and
   steps when they are out. In a game, the game's own ground. */
const X=px=>px/S,Y=py=>-py/S;
function world(){
  if(game?.floors){b.floors=game.floors;b.walls=[-1e9,1e9];return}
  const f=[{a:X(scr.x),b:X(scr.x+scr.w),y:Y(scr.y+scr.h),id:0}];
  wins.forEach((r,i)=>{ // what is in front of an edge hides it; so does the top of the screen
    if(r.y<scr.y+S*2.3||r.y>scr.y+scr.h-S*1.2||r.w<S*3)return;
    let parts=[[Math.max(r.x,scr.x),Math.min(r.x+r.w,scr.x+scr.w)]];
    for(const q of wins.slice(0,i))if(q.y<r.y+2&&q.y+q.h>r.y-S*1.2)parts=parts.flatMap(([a,c])=>[[a,Math.min(c,q.x)],[Math.max(a,q.x+q.w),c]].filter(([s,t])=>t-s>S*1.6));
    parts.forEach(([a,c])=>{if(c-a>S*2)f.push({a:X(a)+.1,b:X(c)-.1,y:Y(r.y),id:r.id,app:r.app})})});
  for(const s of steps)if(s.open)f.push({a:s.a+.1,b:s.b-.1,y:s.y,id:s.id,step:s}); // in front of every window
  b.floors=f;b.walls=[X(scr.x),X(scr.x+scr.w)]}
// The floor it stands on; or, when its middle hangs over an end, the one under two of its paws.
const on=()=>b.floors.reduce((m,f)=>b.at.x>=f.a-.3&&b.at.x<=f.b+.3&&Math.abs(f.y-b.at.y)<.12&&(!m||f.id)?f:m,null)||
  (b.mode==='ground'&&b.floors.find(f=>[8,12,16,20].filter(k=>b.x[k*3]>=f.a&&b.x[k*3]<=f.b&&Math.abs(b.x[k*3+1]-b.R[k]-f.y)<.15).length>1))||null;
const named=f=>f.step?'onto a step on the wall':f.id?`onto the ${f.app||''} window`:'down to the bottom of the screen';

/* Senses: what it notices around it, and remembers for a while. The same things
   steer its body and are told to its brain, in words. */
let keyAt=-1e3,keys=0,front=null,known=new Set,frontApp='',low=false,diary=[],stood=0;
/* Its soul (`Soul`): who it is. Its temperament leans every choice it makes. */
let soul=null;const T=k=>soul?soul.traits[k]:.5,bond=()=>soul?soul.bond:.3;
const felt=(e,text)=>{stir();if(Soul.felt(soul,e,Date.now(),text))host.keep?.()};
const there=()=>Math.max(mouse.at,keyAt),away=()=>now-there()>AWAY; // a person typing with the mouse still is there all the same
const hour=()=>new Date().getHours(),night=()=>hour()>=23||hour()<6,typing=()=>now-keyAt<2.5;
const note=s=>{if(diary.length&&diary[diary.length-1].s===s)diary.pop();diary.push({t:now,s});if(diary.length>8)diary.shift()};
const where=()=>{const f=on();return inBox()?'in the cardboard box, at the bottom of the screen':f?.step?'on a step on the wall':f?.id?`on top of the ${f.app||'a'} window`:'at the bottom of the screen'};
const ago=t=>{const m=Math.round((now-t)/60);return m<1?'just now':m<60?m+' min ago':Math.round(m/60)+' h ago'};
const DOING={sit:'sitting',walk:'walking',climb:'climbing onto a window',type:'typing at your little laptop',nap:'napping',loaf:'lying like a loaf of bread',wash:'washing',scratch:'scratching your ear',stretch:'stretching',play:'playing with a ball of yarn',zoom:'running around',roll:'lying on your side',flop:'lying on your side',purr:'purring',hunt:'stalking the mouse pointer',bat:'boxing at the mouse pointer',notice:'looking at something new',chase:'chasing your tail',sniff:'sniffing',will:'doing what you wanted to do',ask:'telling them that work waits for them',nag:'pawing at the screen, because work still waits for them',stopped:'sulking, because work stopped at a limit',fret:'worrying, because work runs on little',
  heed:'looking at something that came onto the screen',stairs:'going up the steps on the wall',descend:'coming down the steps, because they fold away',down:'jumping down from the steps',
  box:'sitting in a cardboard box',out:'jumping out of a box',flutter:'watching something that flutters about',bask:'lying in a patch of sun',toy:'playing with a wind-up mouse',bird:'watching a little bird',come:'coming to play Zoomies',anew:'waiting at the start of a game of Zoomies',zoomies:'running in a game of Zoomies',ouch:'getting up after running into something in Zoomies'};
function sense(self=false){
  const d=new Date(),at=(b.at.x-b.walls[0])/(b.walls[1]-b.walls[0]),up=Math.round((b.at.y-b.floors[0].y)*S),m=mouse,apps=[...new Set(wins.map(q=>q.app).filter(Boolean))].slice(0,8),most=Object.entries({'sleepy':feel.rest,'playful':feel.play,'curious':feel.look,'loved':feel.love}).sort((a,c)=>c[1]-a[1]).slice(0,2).map(e=>e[0]);
  return['Where you are and what is around you:',
    `- you are ${where()}, ${at<.33?'on the left':at>.67?'on the right':'in the middle'}${up>20?`, ${up} points above the bottom`:''}`,
    self?`- right now you are ${name==='box'&&!inBox()?'going to the cardboard box':DOING[name]||'sitting'}; you feel ${most.join(' and ')}${typing()?'; they are typing':''}`:`- before they spoke to you, you were ${before==='box'&&!inBox()?'looking at the cardboard box':DOING[before]||'sitting'}; you feel ${most.join(' and ')}`,
    `- it is ${d.toLocaleDateString('en',{weekday:'long'})}, ${d.toTimeString().slice(0,5)}${night()?', late at night':''}${low?', and the computer saves its battery':''}`,
    frontApp&&`- they are using ${frontApp}`,apps.length>1&&`- open windows: ${apps.join(', ')}`,
    kits.length&&`- ${kits.length===1?'a kitten is':kits.length+' kittens are'} with you, one for each running session`,
    guest&&kindOf(guest).says(guest),
    game&&`- you are playing Zoomies with them: you run, and they make you jump`,
    ...diary.slice(-6).map(e=>`- ${ago(e.t)}: ${e.s}`)].filter(Boolean).join('\n')}
let before='sit';

/* Needs. */
function need(dt){const still=b.speed<.3;
  const lazy=.6+T('lazy')*.8,play=.5+T('play'),cur=.5+T('curious');
  feel.rest=clamp(feel.rest+dt*(asleep?-.02/lazy:(still?.0015:.02)*(night()?3:1)*lazy),0,1);feel.play=clamp(feel.play+dt*(asleep?.004:.008)*play,0,1);feel.groom=clamp(feel.groom+dt*.006,0,1);feel.look=clamp(feel.look+dt*.02*cur,0,1);feel.love=clamp(feel.love-dt*.002*(1.4-T('warm')*.8),0,1)}

/* Deeds. `yield` waits for the next moment. */
const wait=function*(s){const t=now+s;while(now<t)yield};
/* A word (`voice.js`), and its mouth with it. `needs`: work needs the person. It
   comes from where the animal is on the screen. */
let cry=null,purring=false;const WIDE={ask:.8,low:.7,mew:.6,hiss:.6,trill:.28};
const pan=()=>clamp((b.at.x-b.walls[0])/(b.walls[1]-b.walls[0])*2-1,-1,1)*.55||0;
const say=(word,why='')=>{const s=host.say?.(word,why,pan());if(s)cry={t:now,s,wide:WIDE[word]||.5}};
const hold=(p,o={})=>{if(tone)o={...o,...tone};w.posture=p;w.speed=0;w.nod=0;w.tilt=0;w.tail=o.tail??null;w.sway=o.sway??.10;w.beat=o.beat??.9;w.reach=[null,null,null,null];to.ear=o.ear||[.3,0];to.pupil=o.pupil??.6;to.lid=o.lid??1;to.smile=o.smile??0;to.mouth=to.puff=0;b.hurry=false;w.quick=false;w.flip=right()?1:-1};
const right=()=>Math.cos(b.yaw)>=0,nigh=()=>right()?1:0; // the paw on the person's side

const you=(d=.95)=>{w.yaw=right()?d:PI-d};                 // turned towards the person
const side=(r=right(),d=.16)=>{w.yaw=r?d:PI-d};            // along the screen
const eye=(f=0,u=0)=>{const a=b.yaw+f;return[b.x[12]+9*Math.cos(a),b.x[13]+u,b.x[14]+9*Math.sin(a)]};
const person=()=>[b.x[12]+Math.cos(b.yaw)*1.5,b.x[13]+.6,b.x[14]+12];
const limits=()=>{const f=on()||b.floors[0];return[f.a+.9,f.b-.9]};
function*go(x,v=2.2,p='stand'){const[lo,hi]=limits();x=clamp(x,lo,hi);const t=now+12;hold(p,{tail:v>4?.9:1.25,sway:.12,ear:[.12,0]});
  while(now<t){const d=x-b.at.x;if(Math.abs(d)<(v>4?.6:.2))break;side(d>0,.18);aim=v>4?null:[b.x[12]+Math.sign(d)*5,b.x[13]-.3,3.4];w.speed=Math.min(v,.7+Math.abs(d)*2.2);yield}w.speed=0;aim=null;yield*wait(.2)}
function*jump(x,y,over=.55,soft=!!on()?.step,tz=0){const d=x-b.at.x,dz=tz-b.at.z;if(Math.abs(dz)>.4)w.yaw=Math.atan2(dz*.8,d);else if(Math.abs(d)>.3)side(d>0,.12);w.speed=0;if(inBox()&&tz>-.5)over=Math.max(over,1.15); // out of a box: over its front
  const t0=now+1.2;while(Math.abs(Math.atan2(Math.sin(w.yaw-b.yaw),Math.cos(w.yaw-b.yaw)))>.25&&now<t0)yield;
  hold('coil',{ear:[.05,0],pupil:.95,sway:.3,beat:2});aim=[x,y+.4,tz];w.quick=true;yield*wait(.42);b.hurry=true;w.posture='fly';b.leap(x,y,over,tz);
  yield*wait(.12);while(b.flying()){if(b.vy<-3)w.posture='fall';yield}
  if(soft){w.posture='low';b.hurry=false;aim=null;yield*wait(.5);w.posture='stand';return} // on a narrow step it lands low and stays: a bounce would walk it off
  w.posture='stand';aim=null;yield*wait(.30);b.hurry=false}
function*sit(s=some(3,7)){hold('sit');you(some(.8,1.2));yield*wait(.5);yield*watch(s)}
function*watch(s){const end=now+s;while(now<end){const r=Math.random();aim=r<.35?person():eye(some(-.9,.9),some(-1,2.5));if(r<.2)slow=1;to.ear=[some(.05,.6),0];w.tilt=r>.85?some(-.3,.3):0;feel.look-=.1;yield*wait(some(.8,2.2))}aim=null;w.tilt=0}
function*yawn(){to.lid=.05;to.ear=[.9,-.35];w.nod=.35;for(let i=0;i<20;i++){to.mouth=i/20;yield}yield*wait(.7);to.mouth=0;w.nod=0;yield*wait(.25);to.lid=1;to.ear=[.3,0]}
function*stretch(){side();hold('bow',{tail:1.2,lid:.25,ear:[.7,-.2]});yield*wait(.6);yield*yawn();yield*wait(.4);hold('long',{lid:.5});yield*wait(1.1);hold('stand');yield*wait(.4);feel.rest-=.05}
// A paw in front of the mouth, licked, then drawn over the ear.
const point=(f,u,s)=>{const c=Math.cos(b.gazeYaw),n=Math.sin(b.gazeYaw);return[b.x[12]+f*c-s*n,b.x[13]+u,b.x[14]+f*n+s*c]};
// A place on the face, pushed out to a shell just past the fur, so a paw
// drawn over it stays on the outside: in front of the face, never in the
// head or behind it.
const SKULL=[-.04,.01],SHELL=.47;
const onFace=(f,u,s)=>{const d=hyp(f-SKULL[0],u-SKULL[1],s)||1,k=Math.max(1,SHELL/d);return point(SKULL[0]+(f-SKULL[0])*k,SKULL[1]+(u-SKULL[1])*k,s*k)};
const ease=t=>t*t*(3-2*t);
function*wash(){hold('sit',{lid:.35,ear:[.5,0]});you(1.05);yield*wait(.7);const i=nigh(),z=i?1:-1;aim=eye(z*.25,-3.5);
  for(let k=0;k<3;k++){const t=now;while(now<t+1.2){const q=(now-t)*2*PI*2.1;w.reach[i]=point(.40,-.22+.03*Math.sin(q),z*.10);w.nod=.07*Math.sin(q);to.mouth=.10+.08*Math.sin(q);yield}to.mouth=0;
    // Up the side of the face to just before the ear, then down over the eye
    // to the cheek: the head leans a little into the paw.
    const t2=now;while(now<t2+1.1){const u=(now-t2)/1.1,up=ease(Math.min(1,u/.35)),dn=ease(Math.max(0,(u-.35)/.65)),a=Math.sin(u*PI);
      w.reach[i]=onFace(mix(mix(.40,.30,up),.38,dn),mix(mix(-.18,.22,up),-.05,dn),z*mix(mix(.10,.26,up),.17,dn));
      w.tilt=-z*.16*a;w.nod=.05*a;to.lid=.1;face.ears[i][1]=-.5*a;yield}to.lid=.35}
  w.tilt=0;w.nod=0;w.reach[i]=null;feel.groom=0;yield*wait(.4)}
function*scratch(){hold('sit',{lid:.2,ear:[.9,-.3]});you(.7);yield*wait(.6);const z=nigh(),i=2+z,s=z?1:-1;w.tilt=s*.55;w.nod=-.1;const t=now;while(now<t+1.8){w.reach[i]=point(-.12+.04*Math.sin(now*30),-.10+.04*Math.sin(now*30),s*.36);yield}w.reach[i]=null;w.tilt=0;feel.groom=0;yield*wait(.3);yield*shake()}
function*shake(){const t=now;to.lid=.1;while(now<t+.7){const a=Math.sin((now-t)*24)*(1-(now-t)/.7)*.45;w.tilt=a*.7;face.ears[0][0]=.3+a;face.ears[1][0]=.3-a;hatV[2]+=a*.3;yield}w.tilt=0;to.lid=1}
function*loaf(s=some(8,16)){hold('loaf',{lid:.6,sway:.05,beat:.4});you(some(.6,1));yield*wait(.8);slow=1;const t=now+s;while(now<t){aim=Math.random()<.4?person():null;to.lid=some(.25,.7);if(Math.random()<.4)slow=1;feel.rest-=.02;yield*wait(some(1.5,4))}aim=null}
function*nap(s=some(40,100)){yield*yawn();hold('curl',{lid:0,sway:.02,beat:.25,ear:[.5,-.15]});side(right(),.5);aim=null;yield*wait(1);asleep=true;const t=now+s;
  while(now<t&&feel.rest>.02){yield*wait(some(3,7));if(Math.random()<.35){const e=pick([0,1]);face.ears[e][0]+=.7}if(Math.random()<.15)w.tail=some(-.1,.2)}asleep=false;to.lid=1;yield*wait(.5);yield*stretch()}
function*flop(s=5){side(right(),.25);hold('side',{lid:.55,sway:.28,beat:.6,ear:[.6,-.1]});aim=person();w.tilt=right()?-.45:.45;yield*wait(s)}
function*roll(){yield*flop(1);for(let k=0;k<2;k++){const t=now;while(now<t+1.1){const a=Math.sin((now-t)*9);const z=right()?1:-1;w.reach[0]=point(.1+.1*a,-.28+.06*a,z*.45);w.reach[1]=point(.1-.1*a,-.20-.06*a,z*.5);to.smile=.8;yield}w.reach=[null,null,null,null];yield*wait(.5)}feel.play-=.2}
function*circle(){hold('low',{pupil:1,ear:[.1,0],sway:.7,beat:2});w.posture='stand';b.hurry=true;const z=pick([-1,1]),end=b.yaw+z*2*PI*pick([2,3]);let t=now;while(now<t+4&&(end-b.yaw)*z>.3){w.yaw=b.yaw+z*1.1;w.speed=.9;aim=[b.x[(b.TAIL+6)*3],b.x[(b.TAIL+6)*3+1],b.x[(b.TAIL+6)*3+2]];yield}b.hurry=false;w.speed=0;aim=null;hold('sit',{lid:.7});you();yield*shake();yield*wait(.6);feel.play-=.25}
function*zoom(){const[lo,hi]=limits();to.pupil=1;for(let k=0;k<pick([2,3]);k++){yield*go(right()===(k%2===0)?hi:lo,7);b.hurry=true;yield*wait(.15);b.hurry=false}feel.play-=.5;feel.rest+=.2;yield*sit(3)}
function*stalk(at){ // low, slow, then a wiggle and a spring
  const d0=at()[0]-b.at.x;side(d0>0);hold('low',{pupil:1,ear:[0,0],sway:.22,beat:1.6});w.quick=true;const t=now+5;
  while(now<t){const g=at();aim=[g[0],g[1],0];const d=g[0]-b.at.x;side(d>0);w.speed=Math.abs(d)>1.7?1.3:0;if(Math.abs(d)<1.8)break;yield}
  w.speed=0;const t2=now;while(now<t2+.9){w.yaw=b.yaw+.10*Math.sin((now-t2)*22);const g=at();aim=[g[0],g[1],0];yield}
  const g=at(),[lo,hi]=limits();yield*jump(clamp(g[0]-(right()?.5:-.5),lo,hi),b.at.y,.7);feel.play-=.3}
// Paws at something near: the mouse, the ball.
function*bat(at,n=4){hold('sit',{pupil:1,ear:[.05,0]});w.quick=true;for(let k=0;k<n;k++){const i=k%2,t=now;while(now<t+.30){const g=at(),a=Math.sin((now-t)/.30*PI);aim=[g[0],g[1],.6];const[cx,cy]=[b.x[9],b.x[10]],dx=g[0]-cx,dy=g[1]-cy,l=Math.max(1,hyp(dx,dy)/.68);w.reach[i]=[cx+dx/l*a+.1*Math.cos(b.yaw),cy+dy/l*a-.15*(1-a),b.x[11]+.25+.2*a];yield}w.reach[i]=null;yield*wait(some(.02,.2))}aim=null;feel.play-=.12}
function*play(){ // a ball of yarn, with weight of its own
  const[lo,hi]=limits(),d=right()?1:-1;ball={x:clamp(b.at.x+d*1.6,lo-.5,hi+.5),y:b.at.y+2.2,vx:0,vy:0,a:0,until:now+24};
  yield*wait(.5);for(let k=0;k<5&&ball;k++){const at=()=>[ball?ball.x:b.at.x,ball?ball.y:b.at.y,.1];
    if(Math.abs(ball.x-b.at.x)>2&&Math.random()<.5)yield*stalk(at);else yield*go(ball.x-(ball.x>b.at.x?1:-1)*.75,4.5);if(!ball)break;
    side(ball.x>b.at.x);yield*wait(.12);hold('low',{pupil:1,sway:.4,beat:2});aim=at();const i=pick([0,1]),t=now;let hit=false;
    while(now<t+.35&&ball){const u=(now-t)/.35;w.reach[i]=[mix(b.x[9],ball.x,Math.min(1,u*1.6)),b.at.y+.25+.35*Math.sin(u*PI),.1];if(!hit&&u>.5){hit=true;const s=ball.x>b.at.x?1:-1;if(Math.abs(ball.x-b.at.x)<1.5){ball.vx=s*some(2,6);ball.vy=some(1,6)}}yield}w.reach[i]=null;yield*wait(some(.2,.7))}
  if(ball)ball.until=now+1.5;feel.play=.05;feel.rest+=.1;note('you played with a ball of yarn');aim=null;yield*sit(2)}
function*type(s=some(10,20)){ // at a laptop on the floor, paws on the keys
  const away=kits.length?flank<0:right(),edge=away?b.walls[1]-b.at.x:b.at.x-b.walls[0];side(edge>1.7?away:!away,.42); // not in front of the kittens
  yield*wait(.5);hold('sit',{ear:[.15,0],pupil:.7,tail:null});yield*wait(.7);const d=b.yaw,c=Math.cos(d),n=Math.sin(d);laptop={x:b.at.x+c*.74,y:b.at.y,z:b.at.z+n*.74,yaw:d,k:0}/* close: its keys, from .48 to .84 ahead, under the paws */;const t=now+s;
  aim=[laptop.x+c*.3,b.at.y+.35,laptop.z+n*.3];let look=now+some(3,6),ph=0,amp=.04,lt=now;
  while(now<t){const q=typing();ph+=(now-lt)*(q?13:9);amp+=((q?.06:.04)-amp)*.1;lt=now;if(now>look){look=now+some(4,8);aim=person();slow=1;w.reach[0]=w.reach[1]=null;yield*wait(1.3);aim=[laptop.x+c*.3,b.at.y+.35,laptop.z+n*.3]}
    for(const i of[0,1]){const z=(i?1:-1)*.13,u=Math.max(0,Math.sin(ph+i*PI))*amp, // paws in turn, an even rhythm: a little quicker while they type, never a jump per key
        f=.64+.03*Math.sin(now*3+i);w.reach[i]=[b.at.x+c*f-n*z,b.at.y+.10+u,b.at.z+n*f+c*z]}w.nod=.03*Math.sin(now*5);yield}
  w.reach=[null,null,null,null];aim=null;laptop.until=now+.4;yield*wait(.4)}
function*climb(){ // up to a window or a step, or down from it
  const here=on(),all=b.floors.filter(f=>f!==here&&!(f.step&&flight?.shut)&&Math.abs(f.y-b.at.y)<6.2&&f.b-f.a>1.8);if(!all.length)return yield*walk();
  const up=all.filter(f=>f.y>b.at.y),f=all.find(q=>q.id&&q.id===front&&Math.random()<.5)||pick(up.length&&Math.random()<.7?up:all),x=clamp(b.at.x+some(-1.5,1.5),f.a+1,f.b-1);felt(f.step||here?.step?'stairs':'climb');
  if(f.step||here?.step||here&&f.y<here.y-.3){if(yield*hop(f,2.6))note(`you jumped ${named(f)}`);feel.look-=.3;return yield*sit(4)} // down, or to or from a narrow step: from a good place to a good place
  if(Math.abs(x-b.at.x)>3.5)yield*go(x+(b.at.x<x?-1.6:1.6),3);
  aim=[x,f.y+.3,0];side(x>b.at.x);yield*wait(.7);yield*jump(x,f.y,.6);feel.look-=.3;note(`you jumped ${named(f)}`);yield*sit(4)}
// Something opened or came to the front: what is that?
function*notice(q){stir();const x=X(q.x+q.w/2),y=Y(q.y+q.h*.35);hold(w.posture==='loaf'||w.posture==='sit'?w.posture:'sit',{ear:[.02,0],pupil:.95});w.quick=true;aim=[x,y,1.2];if(w.posture==='sit')side(x>b.at.x,.8);yield*wait(some(1.2,2));w.tilt=pick([-.3,.3]);yield*wait(.8);w.tilt=0;feel.look=Math.min(1,feel.look+.25)}
function*walk(){const[lo,hi]=limits();yield*go(clamp(b.at.x+some(-6,6),lo,hi),pick([1.6,2.2,2.6,5]));feel.look-=.2;if(Math.random()<.5)yield*sniff()}
function*sniff(){hold('stand',{ear:[.1,0]});w.nod=-.7;aim=eye(0,-2);const t=now;while(now<t+1.3){w.nod=-.7+.05*Math.sin(now*28);yield}w.nod=0;aim=null}
function*joy(){say('trill');hold('stand',{pupil:.9,smile:.7,ear:[.1,0],tail:1.4});for(let k=0;k<2;k++)yield*jump(b.at.x,b.at.y,.75);you();yield*wait(.5);hold('sit',{smile:.9});yield*wait(1)}
function*hello(){hold('stand',{tail:1.45,ear:[.05,0],smile:.5,curl:.2});you(1.1);aim=person();yield*wait(.7);slow=1;say('trill');yield*wait(1.3)}
function*ask(){hold('sit',{pupil:.85,ear:[.05,0]});you(1.15);aim=person();yield*wait(.5);host.emote('?');say('ask','needs');const t=now;while(now<t+3){w.reach[1]=point(.30,.10+.10*Math.sin((now-t)*9),.42);yield}w.reach[1]=null;yield*wait(1)}
// Still no answer: it stands up and paws at the glass of the screen, from inside.
function*nag(){if(CALM)return yield*ask();if(roam&&mouse.x>-1e4&&!typing()){const[lo,hi]=limits(),x=clamp(X(mouse.x),lo,hi);yield*go(clamp(x,b.at.x-6,b.at.x+6),3.4)}
  hold('beg',{pupil:.95,ear:[.05,0],sway:.3,beat:1.6});you(1.35);aim=person();yield*wait(.6);
  for(let r=0;r<2;r++){say('ask',r?'':'needs');const t=now;while(now<t+1.7){for(const i of[0,1]){const u=Math.max(0,Math.sin((now-t)*11+i*PI));w.reach[i]=point(.46+.10*u,.20-.34*u*u,i===nigh()?.33:-.33)}yield}
    w.reach=[null,null,null,null];yield*wait(.7)}
  hold('sit',{pupil:.85});you(1.15);aim=person();w.tilt=.3;yield*wait(1.6);w.tilt=0}
// Work runs on little: it can't keep still, and looks to the person.
function*fret(){if(roam&&!CALM){const x=b.at.x,d=right()?1:-1;for(const k of[1,-1]){yield*go(x+d*k*1.5,3.2);to.ear=[.9,-.3];yield*wait(.15)}}
  hold('sit',{ear:[.9,-.35],pupil:.95,sway:.35,beat:2});you(1.1);aim=person();say('low','needs');yield*wait(2.4)}
// A limit is over: it wakes up, and off it goes.
function*ready(){yield*stretch();say('trill','needs');yield*joy()}
// The person saw to it: a slow blink, which is how a cat says it.
function*thanks(){hold('sit',{smile:.9,ear:[.35,0]});you(1.1);aim=person();yield*wait(.4);slow=1;host.emote('♥');say('trill');yield*wait(1.8)}
function*stopped(){yield*yawn();say('low','needs');yield*flop(6)}
function*puzzled(){hold('sit',{ear:[.1,0],pupil:.8});you(1.1);aim=person();w.tilt=.45;host.emote('?');yield*wait(1.6);w.tilt=-.3;yield*wait(.8);w.tilt=0}
// Too much: a round back, all its hair on end, and then its back turned.
function*huff(){side(right(),.1);hold('arched',{ear:[1.2,-.6],pupil:1,sway:.25,beat:3});b.hurry=true;aim=pointer();to.puff=1;say('hiss');yield*wait(1.5);to.puff=0;hold('sit',{ear:[1.2,-.5],pupil:.25,lid:.6,sway:.5,beat:1.6});w.yaw=right()?-1.2:PI+1.2;aim=null;yield*wait(3.5);you();yield*wait(.6)}
function*purr(){hold(w.posture==='loaf'||w.posture==='side'?w.posture:'sit',{lid:.08,smile:.9,ear:[.5,-.1],sway:.15});feel.love=Math.min(1,feel.love+.1);host.emote('♥');while(now<calmTo){const g=touchAt();aim=[g[0],g[1]+.5,g[2]+1.2];w.tilt=clamp((g[0]-b.x[12])*.9,-.4,.4);yield}aim=null;w.tilt=0;to.lid=.6;slow=1;yield*wait(1)}
function*dizzy(){hold('stand',{ear:[1,-.4],lid:.5});b.collapse(1.1);host.emote('✦');yield*wait(1.5);hold('low');aim=null;const t=now;while(now<t+1.3){w.tilt=.15*Math.sin(now*4);w.nod=.08*Math.cos(now*4);yield}hold('sit');yield*shake()}
function*dance(){side(right(),1);for(let k=0;k<6;k++){hold(k%2?'beg':'sit',{smile:.8,ear:[.2,0]});w.tilt=k%2?.35:-.35;const t=now;while(now<t+.45){w.reach[k%2]=point(.35,.15+.15*Math.sin((now-t)*14),k%2?.3:-.3);yield}host.emote('♪')}hold('sit');yield*wait(.4)}
function*fall(){w.posture='fall';b.hurry=true;while(b.mode==='air')yield;hold('stand');yield*wait(.4)}

/* The world. Now and then something comes onto the screen by itself, stays a
   while and goes again: a few steps on the wall, a cardboard box, a butterfly (a
   moth at night), a patch of sun, a wind-up mouse, a little bird. One at a time,
   while the person is there, never in a game. What it does with each is its own:
   whether it goes to it at all, how close it dares, what it does there and for
   how long come from its temperament and how it feels, and with a brain it may
   also choose one as a place to go. They are made of the same light as it is, on
   a picture of their own wherever they are (`Fur.scene`); what can be in front of
   it is drawn in its own picture too. Nothing goes from under a paw, or with the
   animal in it. */
let guest=null,lived=0,guestDue=some(100,240),lastKind='';
const weigh=l=>{const c=l.filter(q=>q[1]>0);let r=Math.random()*c.reduce((a,q)=>a+q[1],0);for(const q of c)if((r-=q[1])<=0)return q[0];return c[0]?.[0]};
const pop=t=>t<=0?0:t>1.2?1:1-Math.exp(-6*t)*Math.cos(10*t); // out with a spring: a little too far, and back
// The floor under a point; the bottom of the screen if there is no other.
const below=(x,y)=>b.floors.reduce((m,f)=>x>=f.a-.2&&x<=f.b+.2&&f.y<=y+.05&&f.y>m.y?f:m,b.floors[0]);
const kindOf=g=>GUESTS[g.kind],paws=(p,r)=>[8,12].some(k=>hyp(b.x[k*3]-p[0],b.x[k*3+1]-p[1],b.x[k*3+2]-p[2])<r);
function visit(){
  if(guest||game||!placed||b.pin||b.mode!=='ground'||b.flying())return false;
  if(!roam||CALM||asleep||away()||host.talking()||typing()||low||QUICK.has(name))return false;
  const k=weigh(Object.entries(GUESTS).map(([n,q])=>[n,q.can()*(n===lastKind?.15:1)]));if(!k)return false;
  const g=GUESTS[k].come();if(!g)return false;
  guest=Object.assign(g,{kind:k,at:now,went:0,leaving:0});lastKind=k;note(GUESTS[k].came(g));world();
  if(QUICK.has(name))then=['heed'];else start('heed');
  return true}
function guestTick(dt){
  if(!away())lived+=dt;
  b.inside=guest?.kind==='box'&&inBox()?{x0:guest.x-BOX.w/2+.035,x1:guest.x+BOX.w/2-.035,z0:BOX.z-BOX.d/2+.035,z1:BOX.z+BOX.d/2-.035,top:guest.y+BOX.h}:null; // its walls hold it
  if(!guest){if(game)guestDue=Math.max(guestDue,lived+300);else if(lived>guestDue){guestDue=lived+some(20,40);visit()}return} // if it can't be now, soon; not just after a game
  const g=guest,kd=kindOf(g);
  if(!g.leaving&&(game||now>g.until&&kd.may(g)))bye();
  if(!kd.tick(g,dt)){guest=null;guestDue=lived+some(240,600);world()}}
// Its time is up: it goes, in its own way.
function bye(){const g=guest;if(!g||g.leaving)return;g.leaving=now;kindOf(g).go(g)}
// Gone at once: the screen changed under it.
function clear(){if(!guest)return;if(guest.kind==='steps'){flight=null;steps=[]}guest=null;world()}
// Eyes on it for a while, wherever it goes.
function*eyeOn(g,s){const t=now+s;while(now<t&&guest===g){aim=kindOf(g).where(g);yield}}
// Something came: it stops and looks, with a tilt of the head. What came down with a bump may make it start.
function*heed(){const g=guest;if(!g)return;const kd=kindOf(g);
  hold(w.posture==='loaf'?'loaf':'sit',{ear:[.02,0],pupil:.95});w.quick=true;side(kd.where(g)[0]>b.at.x,.6);
  const t=now+2.5;while(kd.falling?.(g)&&guest===g&&now<t){aim=kd.where(g);yield}
  if(kd.sudden&&Math.random()<.75-T('bold')*.6){hold('low',{ear:[1.1,-.5],pupil:1});to.puff=.5;b.hurry=true;yield*eyeOn(g,.7);to.puff=0;b.hurry=false;hold('sit',{ear:[.05,0],pupil:.95})}
  yield*eyeOn(g,some(.9,1.4));w.tilt=pick([-.35,.35]);yield*eyeOn(g,.6);w.tilt=0;
  if(kd.heed&&guest===g)yield*kd.heed(g);
  aim=null;feel.look=Math.min(1,feel.look+.3);feel.play=Math.min(1,feel.play+.1)}

/* Steps: shelves come out of the wall one after another, like those put up for
   cats at home, and fold away again. If it goes up, how far it dares, what it does
   on the way and how it comes down are its own (`stairs`). A step never folds
   under a paw, or while anyone is in the air. */
let stepN=0;
// A way up from where it stands: each step a jump from the one before, with room for its head under the next.
function layout(){
  const here=on()||b.floors[0],lo=X(scr.x)+.5,hi=X(scr.x+scr.w)-.5,ceil=Y(scr.y)-3.2,room=ceil-here.y;
  if(room<3.4)return null;
  for(let n=0;n<40;n++){
    const many=3+(Math.random()*4|0),rise=clamp(room/(many+.5),1.25,2.3),hill=many>3&&Math.random()<.3,keep=hill?1:pick([1,1,1,.7,.4,0]),l=[]; // a flight, a wander, a zigzag; or up and down again
    let d=b.at.x-lo<hi-b.at.x?1:-1,p={a:b.at.x,b:b.at.x},y=here.y;if(Math.random()<.25)d=-d;
    for(let i=0;i<many;i++){const up=!hill||i<Math.ceil(many/2),w=some(3,3.8)+(i===many-1&&!hill?.8:0),r=i?rise*some(.85,1.15):Math.max(2.3,rise)*some(1,1.12);let s=null;
      for(const e of!i||Math.random()<keep?[d,-d]:[-d,d]){const g=i?some(.3,1.1):some(.5,1.4),a=e>0?p.b+g:p.a-g-w,q={a,b:a+w,y:y+(up?1:-1)*r};
        // Never so low over a floor that a head under it, or a cat sitting up, would get caught on it; nor just under the edge of
        // one, where a head going up passes it and comes down on it.
        if(q.a<lo||q.b>hi||q.y>ceil||l.some(o=>o.a<q.b-.3&&o.b>q.a+.3&&Math.abs(o.y-q.y)<2.7)||b.floors.some(f=>!f.step&&f.a<q.b+.3&&f.b>q.a-.3&&q.y>f.y-2.4&&q.y<f.y+2.2))continue;s=q;d=e;break}
      if(!s)break;l.push(s);p=s;y=s.y}
    if(l.length>=3)return l}
  return null}
// Their time is up: they fold away, the furthest first. Up on one, it comes down.
function fold(){if(!flight||flight.shut)return;flight.shut=now;flight.next=now+.6;note('the steps folded away into the wall again');
  if(on()?.step&&!asleep&&!b.pin&&name!=='descend'){if(QUICK.has(name))then=['descend'];else start('descend')}}
const paw=s=>[8,12,16,20].some(k=>b.x[k*3]>s.a-.3&&b.x[k*3]<s.b+.3&&Math.abs(b.x[k*3+1]-s.y)<.6);
const kitOn=s=>kits.some(c=>{const q=c.b;return!c.new&&Math.abs(q.at.y*K-s.y)<.25&&q.at.x*K>s.a-.5&&q.at.x*K<s.b+.5});
// How far out of the wall a step is: out with a spring, in again quickly.
const slid=s=>!s.seen?0:s.gone?1-ease(clamp((now-s.gone)/.45,0,1)):pop(now-s.out);
/* Oak, with felt on top to land on, on two iron brackets; a shadow on the wall under it. */
thing('shelf',(m,c)=>{const o=c(0xc99a62,.18),g=c(0xb4824c,.1),e=c(0xa5733d,.1);m.box([-.5,-.17,0],[.5,0,.94],o).box([-.5,-.014,.915],[.5,0,.94],c(0xdcb27b,.3));
  for(const y of[-.11,-.062])m.box([-.5,y,.94],[.5,y+.007,.944],g);m.box([-.5,-.17,0],[-.496,0,.944],e).box([.496,-.17,0],[.5,0,.944],e).box([-.476,0,.05],[.476,.024,.875],c(0x8fa58a,.04))});
thing('bracket',(m,c)=>{const k=c(0x3b3735,.5);m.box([-.034,-.6,0],[.034,0,.045],k).box([-.03,-.055,0],[.03,0,.66],k);for(let i=0;i<6;i++){const t=(i+.5)/6;m.box([-.026,-.56+.5*t-.03,.05+.55*t-.05],[.026,-.56+.5*t+.03,.05+.55*t+.05],k)}
  for(const y of[-.12,-.5])m.ball(.016,c(0x77706a,.9),[0,y,.05])});
const WALL=-.62; // the wall the steps come out of, behind the line it walks along
const stepsKind={
  can:()=>layout()?1:0,
  come(){const l=layout();if(!l)return null;flight={at:now,until:now+some(110,230),shut:0,next:0,went:0};
    steps=l.map((s,i)=>({...s,id:'step'+(++stepN),out:now+.2+i*.17,seen:false,open:false,gone:0}));return{until:flight.until}},
  came:()=>'steps came out of the wall, one after another',
  may:g=>name!=='stairs'||now>g.until+90, // not in the middle of a climb
  go:()=>fold(),
  tick(){if(!flight)return false;
    for(const s of steps){if(!s.seen&&now>=s.out)s.seen=true;if(s.seen&&!s.open&&!s.gone&&now>s.out+.35){s.open=true;world()}}
    if(flight.shut&&now>flight.next){flight.next=now+.28;
      if(!(b.pin||b.flying()||b.mode!=='ground'||kits.some(c=>c.b.flying()||c.b.mode!=='ground'))){
        // Never the one it stands on, nor one a kitten stands on, nor the way down from where it is.
        const at=on()?.step||steps.find(s=>s.open&&paw(s)),l=steps.filter(s=>!s.gone&&s!==at&&!(s.open&&(paw(s)||kitOn(s)||at&&s.y<=at.y+.5)));
        if(l.length){const far=s=>Math.abs((s.a+s.b)/2-b.at.x)+Math.abs(s.y-b.at.y),s=l.sort((p,q)=>far(q)-far(p))[0];s.gone=now;s.open=false;world()}}}
    steps=steps.filter(s=>!s.gone||now-s.gone<.6);
    if(flight.shut&&!steps.length){flight=null;return false}
    return true},
  where:()=>{const s=steps.find(q=>!q.gone)||steps[0];return s?[(s.a+s.b)/2,s.y+.2,0]:eye(0,2)},
  heed:function*(){for(const s of steps.filter(s=>!s.gone).slice(1)){aim=[(s.a+s.b)/2,s.y+.2,0];yield*wait(some(.35,.7))}},
  deed:'stairs',
  // They draw the bold and the curious, less each time; the lazy may let them be.
  pull:()=>!flight||flight.shut||!steps.some(s=>s.open)?0:(.3+feel.play*.5+feel.look*.4)*(.25+T('bold')+T('curious')*.5)*(1-T('lazy')*.4)*2/(1+flight.went*.8),
  says:()=>flight&&steps.some(s=>s.open)&&`- ${steps.filter(s=>s.open).length} steps came out of the wall ${ago(flight.at)}, like shelves you can jump up${flight.shut?'; they are folding away again':''}`,
  called:()=>'the steps',
  spots(g,add){const up=b.floors.filter(f=>f.step&&!flight?.shut&&route(f)),top=up.reduce((m,f)=>f.y>(m?.y??-1e9)?f:m,null); // by their order on the way up: the first is the one nearest to where they start
    up.forEach((f,i)=>add(`step ${i+1} of the ${up.length} steps on the wall${f===top?', the highest':''}`,(f.a+f.b)/2,f))},
  parts(g,put){for(const s of steps){const k=slid(s);if(k<=.002)continue;const S0=[0,0,k];
    put('shelf',[s.b-s.a,0,0],[0,1,0],S0,[(s.a+s.b)/2,s.y,WALL]);for(const x of[s.a+.5,s.b-.5])put('bracket',[1,0,0],[0,1,0],S0,[x,s.y-.17,WALL])}},
  paint(){let a=1e9,c=-1e9,lo=1e9,hi=-1e9;const l=[];
    for(const s of steps){const k=Math.min(1,slid(s));if(k<=.002)continue;a=Math.min(a,s.a);c=Math.max(c,s.b);lo=Math.min(lo,s.y);hi=Math.max(hi,s.y);
      for(let x=s.a+.35;x<s.b-.2;x+=.7)l.push([x+.12,s.y-.36,.52,.75*k]);for(const x of[s.a+.5,s.b-.5])l.push([x+.1,s.y-.55,.16,.8*k])}
    if(a>c)return null;
    return{r:[a-.9,lo-1.3,c+.9,hi+.6],walls:[{g:WALL,l}],key:steps.every(s=>s.open&&now-s.out>1.3)?'steps:'+steps.map(s=>s.id).join():null}},
  lively:()=>steps.some(s=>!s.open||s.gone||now-s.out<1.3)};

/* A cardboard box. It drops onto the bottom of the screen, its flaps spring open,
   and it stays a while; then they fold shut and it is lifted away. It stands
   behind the line the animal walks along, so it walks past in front of it, and
   in it, it is behind its front. Every cat knows what a box is for (`boxed`). */
const BOX={w:1.8,h:.9,d:1.3,z:-1.32};
const inBox=()=>guest?.kind==='box'&&b.mode==='ground'&&b.at.z<-.7&&Math.abs(b.at.x-guest.x)<BOX.w/2;
thing('carton',(m,c)=>{const o=c(0xc8a06e,.08),lo=c(0x6b5136,.03),hi=c(0xb48f62,.05),{w,h,d}=BOX,x=w/2,z=d/2,t=.035,e=.005;
  m.box([-x,0,z-t],[x,h,z],o).box([-x,0,-z],[x,h,-z+t],o).box([-x,0,-z],[-x+t,h,z],o).box([x-t,0,-z],[x,h,z],o).box([-x,0,-z],[x,.03,z],lo); // four sides and a bottom
  // Inside, the light falls off towards the bottom: it reads as a hollow from the first look.
  const wall=(p,n)=>{const q=p.map((a,k)=>m.v(a,n,k<2?lo:hi));m.tri(q[0],q[1],q[2]);m.tri(q[0],q[2],q[3])},X0=-x+t,X1=x-t,Z0=-z+t,Z1=z-t,y0=.03,y1=h-e;
  wall([[X0,y0,Z0],[X1,y0,Z0],[X1,y1,Z0],[X0,y1,Z0]],[0,0,1]);wall([[X0,y0,Z1],[X1,y0,Z1],[X1,y1,Z1],[X0,y1,Z1]],[0,0,-1]);
  wall([[X0,y0,Z0],[X0,y0,Z1],[X0,y1,Z1],[X0,y1,Z0]],[1,0,0]);wall([[X1,y0,Z0],[X1,y0,Z1],[X1,y1,Z1],[X1,y1,Z0]],[-1,0,0]);
  const r=c(0xe0c597,.1);for(const[a,b2]of[[[-x,h,z-t],[x,h+.006,z]],[[-x,h,-z],[x,h+.006,-z+t]],[[-x,h,-z],[-x+t,h+.006,z]],[[x-t,h,-z],[x,h+.006,z]]])m.box(a,b2,r); // the cut edge of the board, light along the rim
  m.box([-.11,0,z],[.11,.17,z+.004],c(0xddc8a0,.45)); // tape over the seam
  const p=c(0x5b4636,.05);for(const a of[-.66,-.5]){m.box([a-.012,.2,z],[a+.012,.36,z+.005],p);const q=[[a-.045,.36],[a+.045,.36],[a,.43]].map(([u,v])=>m.v([u,v,z+.005],[0,0,1],p));m.tri(q[0],q[1],q[2])} // this way up
  m.box([.3,.16,z],[.68,.4,z+.004],c(0xf2ede3,.2));for(let k=0;k<9;k++){const u=.34+k*.035+(k%3)*.005;m.box([u,.2,z+.004],[u+(k%2?.01:.017),.31,z+.007],c(0x2a2522,.1))}}); // a label
thing('flap',(m,c)=>{m.box([-.5,.012,0],[.5,.03,1],c(0xc29a69,.08)).box([-.5,0,0],[.5,.012,1],c(0xb7966c,.05)).box([-.5,0,.985],[.5,.03,1],c(0xe0c597,.1))}); // the outside, the paler inside, and its cut edge
const boxKind={sudden:true,
  can:()=>b.floors[0].b-b.floors[0].a>8?1:0,
  come(){const f=b.floors[0],lo=f.a+1.6,hi=f.b-1.6,d=pick([-1,1])*some(3,6.5);let x=clamp(b.at.x+d,lo,hi);if(Math.abs(x-b.at.x)<2.6)x=clamp(b.at.x-d,lo,hi);if(Math.abs(x-b.at.x)<2.6)return null;
    return{x,y:f.y,lift:Y(scr.y)-f.y+1,vy:0,fl:0,sq:0,sv:0,landed:0,until:now+some(120,260)}},
  came:()=>'a cardboard box dropped onto the bottom of the screen',
  may:()=>!inBox()&&!(name==='box'&&b.flying()),
  go(g){g.vy=0},
  falling:g=>!g.landed,
  tick(g,dt){g.y=b.floors[0].y;
    if(!g.landed){g.vy-=39*dt;g.lift+=g.vy*dt;if(g.lift<=0){g.lift=0;g.landed=now;g.amp=Math.min(2.4,-g.vy*.07)/17;g.vy=0}}
    else if(g.leaving){const t=now-g.leaving;g.fl=Math.max(0,g.fl-dt*3);if(t>.45){g.vy+=24*dt;g.lift+=g.vy*dt}if(g.lift>Y(scr.y)-g.y+2)return false}
    else g.fl=pop(now-g.landed-.25);
    const t=g.landed?now-g.landed:0;g.sq=g.landed&&t<1.5?g.amp*Math.exp(-6.5*t)*Math.sin(17*t):0; // a bump: down, and up again; in time since it landed, so as steady at ten frames a second as at a hundred
    // It is solid: what stands beside it stands in front of its walls, not in them.
    const front=BOX.z+BOX.d/2+.25;if(g.landed&&b.mode==='ground'&&!inBox()&&Math.abs(b.at.x-g.x)<BOX.w/2+.55&&b.at.z<front&&b.at.z>BOX.z-BOX.d/2-.2)b.at.z=Math.min(front,b.at.z+dt*2.5);
    if(inBox()){const m=BOX.w/2-.55,dx=b.at.x-g.x,dz=b.at.z-BOX.z;if(Math.abs(dx)>m)b.at.x-=Math.sign(dx)*Math.min(Math.abs(dx)-m,dt*.8);if(Math.abs(dz)>.2)b.at.z-=Math.sign(dz)*Math.min(Math.abs(dz)-.2,dt*.8)} // and inside it, it settles in the middle
    return true},
  where:g=>[g.x,g.y+g.lift+BOX.h*.7,BOX.z],
  deed:'box',
  pull:g=>!g.landed||inBox()?0:(.4+feel.look*.4+feel.play*.3+feel.rest*T('lazy')*.5)*(.45+T('curious')*.7+T('play')*.3)*(g.went?.55:1),
  says:g=>`- a cardboard box dropped onto the bottom of the screen ${ago(g.at)}${inBox()?', and you are sitting in it':', big enough for you to get into'}`,
  called:()=>'the box',
  spots(g,add){if(g.landed)add('the box',g.x,b.floors[0],{into:1})},
  parts(g,put){const{w,h,d,z}=BOX,s=g.sq,sx=1+s*.5,sy=1-s,y=g.y+g.lift,H=y+h*sy;put('carton',[sx,0,0],[0,sy,0],[0,0,sx],[g.x,y,z],1);
    // A flap turns about its edge, from lying shut over the box to open.
    const flap=(hx,hz,inw,F,wid,len,open)=>{const a=open*g.fl,c=Math.cos(a),n=Math.sin(a);put('flap',F.map(v=>v*wid*sx),[-inw[0]*n,c,-inw[2]*n],[inw[0]*c*len,n*len,inw[2]*c*len],[g.x+hx*sx,H,z+hz*sx],1)};
    flap(0,d/2,[0,0,-1],[1,0,0],w,d/2-.01,3.95);flap(0,-d/2,[0,0,1],[1,0,0],w,d/2-.01,2.25);flap(w/2,0,[-1,0,0],[0,0,1],d,.52,2.15);flap(-w/2,0,[1,0,0],[0,0,1],d,.52,2.15)}, // the front hangs open over its front, the back stands up behind
  paint(g){const a=.95*Math.exp(-g.lift*.35),t=g.landed?now-g.landed:9,floors=g.lift<3?[{g:g.y,l:[[g.x-.55,BOX.z+.25,.8,a],[g.x+.55,BOX.z+.25,.8,a],[g.x,BOX.z+.5,1.15,a*.55]]}]:[];
    if(t<.7)floors.push({g:g.y,c:[.72,.65,.55,.5*(1-t/.7)],l:[-1,1].map(s=>[g.x+s*(1.1+t*1.2),BOX.z+.6,.35+t*.6,.8])}); // a puff of dust
    const lo=g.lift>.01?Math.max(g.y-.3,g.y+g.lift-2.9):g.y-.3; // falling or lifted, a picture as tall as it goes along with it
    return{r:[g.x-2.4,lo,g.x+2.4,lo+(g.lift>.01?5.4:2.9)],floors,key:g.landed&&!g.leaving&&t>1.4&&Math.abs(g.sq)<.002?'box:'+g.x:null}},
  lively:g=>!g.landed||!!g.leaving||now-g.landed<1.5};

/* A butterfly in the day, a moth at night. It flutters about near the animal,
   rests now and then, on a floor or on its head, and is off when it has had
   enough of it, or of being swiped at. */
const wing=(pts,base,rim,spot)=>(m,c)=>{const n=[0,1,0],P=pts.map(([x,z])=>[x,0,z]),Q=P.map(q=>q.map(v=>v*.7)),o=m.v([0,0,0],n,c(base,.12));
  const qi=Q.map(q=>m.v(q,n,c(base,.12))),qr=Q.map(q=>m.v(q,n,c(rim,.08))),pi=P.map(q=>m.v(q,n,c(rim,.08)));
  for(let i=0;i<P.length-1;i++){m.tri(o,qi[i],qi[i+1]);m.tri(qr[i],pi[i],pi[i+1]);m.tri(qr[i],pi[i+1],qr[i+1])}
  if(spot)P.forEach((q,i)=>{if(i%2&&i<P.length-2)m.ball(.012,c(spot,.1),[q[0]*.85,.003,q[2]*.85],[1,.25,1])})};
const FORE=[[.01,.01],[.07,.06],[.13,.14],[.15,.21],[.1,.25],[.03,.24],[-.02,.17],[-.03,.07],[-.01,.01]],HIND=[[-.01,.01],[-.03,.05],[-.06,.11],[-.11,.15],[-.15,.13],[-.155,.07],[-.1,.03],[-.04,.01]];
thing('bfore',wing(FORE,0xef8a2b,0x2a211e,0xf6eedc));thing('bhind',wing(HIND,0xe9792a,0x2a211e,0xf6eedc));
thing('mfore',wing(FORE.map(([x,z])=>[x*1.05,z*1.1]),0xcfc2a8,0x9c8d72));thing('mhind',wing(HIND.map(([x,z])=>[x*1.1,z*1.05]),0xd9cdb6,0xa89a80));
thing('bbody',(m,c)=>{const k=c(0x2a211e,.3);m.ball(.02,k,[0,0,0],[3.4,1,1]).ball(.024,k,[.07,.006,0]);for(const z of[-1,1]){m.strip([[.08,.01,z*.008],[.12,.04,z*.03],[.15,.06,z*.045]],.003,k,[0,1,0]);m.ball(.007,k,[.15,.06,z*.045])}});
thing('mbody',(m,c)=>{const k=c(0x9c8d72,.05);m.ball(.03,k,[0,0,0],[2.6,1.1,1.1]).ball(.026,k,[.07,.008,0]);for(const z of[-1,1])m.strip([[.08,.012,z*.01],[.13,.035,z*.04]],.006,k,[0,1,0])});
function takeOff(g){g.rest=null;g.landing=null;const p=g.p;g.goal=[p[0]+some(-1.5,1.5),p[1]+some(1,2),some(-.5,.5)];g.goalAt=now+some(1,2);g.v[1]+=2.4}
const flutterKind={
  can:()=>1,
  come(){const from=b.at.x-X(scr.x)>X(scr.x+scr.w)-b.at.x?-1:1,x=from>0?X(scr.x+scr.w)+.6:X(scr.x)-.6,moth=night()||hour()>=20||hour()<7;
    return{moth,p:[x,b.at.y+some(2.5,4),some(-.4,.4)],v:[-from*1.5,0,0],goal:null,goalAt:0,ph:Math.random()*6,rest:null,landing:null,scared:0,yaw:from>0?PI:0,until:now+some(60,110)}},
  came:g=>g.moth?'a moth flew in':'a butterfly flew in',
  may:()=>true,
  go(g){const right=g.p[0]>b.at.x;g.leave=[right?X(scr.x+scr.w)+2:X(scr.x)-2,Y(scr.y)+1.5,0];takeOff(g);g.goal=g.leave},
  tick(g,dt){const p=g.p,v=g.v;g.ph+=dt*(g.rest?1.3:g.moth?26:17);
    if(g.scared>=4&&!g.leaving)bye();
    if(g.rest){const r=g.rest;
      if(r.on==='cat'){p[0]=b.x[12];p[1]=b.x[13]+.47;p[2]=b.x[14];g.yaw=b.gazeYaw+r.turn;if(b.speed>.8||b.flying()||b.pin||b.mode!=='ground')takeOff(g)}
      else if(Math.abs(below(p[0],p[1]+.1).y+.02-p[1])>.06)takeOff(g); // what it sat on moved, or went
      if(g.rest&&(now>r.until||paws(p,.75)))takeOff(g)}
    else{
      if(!g.leaving&&(!g.goal||now>g.goalAt||hyp(g.goal[0]-p[0],g.goal[1]-p[1],g.goal[2]-p[2])<.14)){
        if(g.landing&&g.goal&&hyp(g.goal[0]-p[0],g.goal[1]-p[1],g.goal[2]-p[2])<.2){g.rest={...g.landing,until:now+some(3,8)};g.landing=null}
        else if(Math.random()<.3&&now-g.at>6){ // somewhere to sit
          const still=b.mode==='ground'&&!b.pin&&b.speed<.2&&['sit','loaf','nap','bask','box','heed','flutter','look'].includes(name)&&!w.reach.some(Boolean);
          if(still&&Math.random()<.45){g.landing={on:'cat',turn:some(-1,1)};g.goal=[b.x[12],b.x[13]+.5,b.x[14]]}
          else{const x=clamp(b.at.x+some(-4,4),X(scr.x)+1,X(scr.x+scr.w)-1),f=below(x,b.at.y+3);g.landing={on:'floor'};g.goal=[x,f.y+.02,some(-.3,.2)]}
          g.goalAt=now+6}
        else{g.goal=[clamp(b.at.x+some(-3.2,3.2),X(scr.x)+1,X(scr.x+scr.w)-1),Math.min(b.at.y+some(1.2,3.4),Y(scr.y)-1),some(-.8,.8)];g.goalAt=now+some(2,4)}}
      if(g.landing?.on==='cat')g.goal=[b.x[12],b.x[13]+.5,b.x[14]];
      const d=[0,1,2].map(i=>g.goal[i]-p[i]),l=hyp(...d)||1,sp=(g.leaving?2.4:g.moth?1.1:1.5)*(g.landing?Math.min(1,l*1.5+.15):1);
      for(let i=0;i<3;i++){v[i]+=(d[i]/l*sp-v[i])*Math.min(1,dt*2.6)+some(-1,1)*dt*(g.moth?9:6);p[i]+=v[i]*dt}
      p[1]+=Math.cos(g.ph)*.4*dt;if(Math.abs(v[0])>.15)g.yaw=Math.atan2(v[2]*.5,v[0]);
      if(!g.leaving&&paws(p,.55)){g.scared++;v[1]+=3;v[0]+=Math.sign(p[0]-b.x[12])*2;g.goal=null;g.landing=null} // a swipe: away, up
      const f=below(p[0],p[1]);if(p[1]<f.y+.08){p[1]=f.y+.08;v[1]=Math.abs(v[1])}}
    return!(g.leaving&&(p[1]>Y(scr.y)+.8||p[0]<X(scr.x)-1.5||p[0]>X(scr.x+scr.w)+1.5))},
  where:g=>g.p,
  deed:'flutter',
  pull:g=>(.3+feel.play*.6+feel.look*.3)*(.3+T('play')*.8+T('curious')*.4)*(1-T('lazy')*.3)/(1+g.went*.6),
  says:g=>`- a ${g.moth?'moth':'butterfly'} is ${g.rest?.on==='cat'?'sitting on your head':g.rest?'sitting down near you':'fluttering about near you'}`,
  called:g=>g.moth?'the moth':'the butterfly',
  spots(g,add){const f=below(g.p[0],g.p[1]);add(kindOf(g).called(g),g.p[0],f)},
  parts(g,put){const p=g.p,c=Math.cos(g.yaw),s=Math.sin(g.yaw),F=[c,0,s],U=[0,1,0],Z=[-s,0,c],mo=g.moth?'m':'b',a=g.rest?.95+.5*Math.sin(g.ph):.35+1.0*Math.sin(g.ph),k=(g.moth?1.15:1)*1.35; // a little larger than life, to be seen
    put(mo+'body',F.map(v=>v*k),U.map(v=>v*k),Z.map(v=>v*k),p,1);
    for(const e of[1,-1]){const ca=Math.cos(a),sa=Math.sin(a),S=[Z[0]*ca*e,sa,Z[2]*ca*e],N=[-Z[0]*sa*e,ca,-Z[2]*sa*e];for(const n of['fore','hind'])put(mo+n,F.map(v=>v*k),N,S.map(v=>v*k),p,1)}},
  paint(g){const p=g.p,f=below(p[0],p[1]),h=p[1]-f.y,near=h<3;
    return{r:[p[0]-.8,near?f.y-.3:p[1]-.6,p[0]+.8,p[1]+.7],floors:near?[{g:f.y,l:[[p[0],p[2],.16+h*.06,.6*Math.exp(-h*.55)]]}]:[]}},
  lively:()=>true};

/* A patch of sun, in the day: a beam comes in from above and lies on the bottom
   of the screen, dust turning in it. It moves on slowly, as the sun does, and
   fades when a cloud comes. A warm one lies down in it (`bask`). */
const SUNLIGHT=[1,.9,.66];
const motePos=(g,m)=>[g.x-g.len/2+m.u*g.len-m.h*.55,g.y+m.h,-.9];
const sunKind={
  can:()=>{const h=hour(),f=b.floors[0];return h>=8&&h<18&&f.b-f.a>9?.9:0},
  come(){const f=b.floors[0],len=some(2.6,3.4),x=clamp(b.at.x+pick([-1,1])*some(2,6),f.a+len,f.b-len);
    return{x,y:f.y,len,dir:pick([-1,1]),v:some(.012,.02),k:0,motes:Array.from({length:14},()=>({u:Math.random(),h:Math.random()*3.6,s:some(.6,1.4),ph:Math.random()*6})),until:now+some(150,260)}},
  came:()=>'a patch of sun came in and lay on the bottom of the screen',
  may:()=>true,go(){},
  tick(g,dt){const f=b.floors[0];g.y=f.y;g.k=g.leaving?Math.max(0,g.k-dt/5):Math.min(1,g.k+dt/4);g.x=clamp(g.x+g.dir*g.v*dt,f.a+g.len/2,f.b-g.len/2);
    for(const m of g.motes){m.h+=dt*.06*m.s;m.u=(m.u+Math.sin(now*.3*m.s+m.ph)*dt*.012+1)%1;if(m.h>3.6)m.h-=3.6}
    return!(g.leaving&&g.k<=0)},
  where:g=>[g.x,g.y+.3,-.6],
  deed:'bask',
  pull:g=>g.leaving||g.k<.5?0:(.25+feel.rest*.7+(1-feel.play)*.2)*(.3+T('lazy')*.8+T('warm')*.5)*(g.went?.5:1),
  says:g=>`- a patch of sun lies on the bottom of the screen${sunOn()>.3?', and you are lying in it, warm':''}`,
  called:()=>'the patch of sun',
  spots(g,add){add('the patch of sun',g.x,b.floors[0])},
  parts(){},
  paint(g){const x0=g.x-g.len/2,x1=g.x+g.len/2,H=4.2,k=g.k,A=.13*k,v=[],col=a=>SUNLIGHT.map(c=>c*a).concat(a);
    // The beam: soft at its sides, fading upwards.
    const U=[0,.14,.86,1],UA=[0,1,1,0],R=[0,.35,.7,1],RA=[1,.6,.22,0],P=(i,j)=>[x0+U[i]*g.len-R[j]*H*.55,g.y+R[j]*H,-.9,...col(A*UA[i]*RA[j])];
    for(let j=0;j<3;j++)for(let i=0;i<3;i++){const a=P(i,j),b0=P(i+1,j),c=P(i+1,j+1),d=P(i,j+1);v.push(...a,...b0,...c,...a,...c,...d)}
    const dust=[];for(const m of g.motes){const p=motePos(g,m),e=Math.min(m.u/.14,(1-m.u)/.14,1),a=.75*k*e*(1-m.h/3.6)*(.55+.45*Math.sin(now*2*m.s+m.ph)),r=.024,c=col(a);
      dust.push(p[0]-r,p[1],p[2],...c,p[0],p[1]+r,p[2],...c,p[0]+r,p[1],p[2],...c,p[0]-r,p[1],p[2],...c,p[0]+r,p[1],p[2],...c,p[0],p[1]-r,p[2],...c)}
    const lit=[];for(let i=0;i<5;i++)lit.push([x0+g.len*(i+.5)/5,-.55,g.len/5*1.15,1]);
    return{r:[x0-H*.55-.4,g.y-.3,x1+.4,g.y+H+.4],walls:[{g:-1.6,c:[...SUNLIGHT,.2*k],l:[[g.x-.3,g.y+.35,g.len*.45,1]]}],mid:[{v:new Float32Array(v)}],floors:[{g:g.y,c:[...SUNLIGHT,.5*k],l:lit}],front:[{v:new Float32Array(dust)}]}},
  lively:()=>false};
// How much of it lies in the sun.
const sunOn=()=>{const g=guest;if(g?.kind!=='sun'||Math.abs(b.at.y-g.y)>.3)return 0;return g.k*clamp((g.len/2+.3-Math.abs(b.at.x-g.x))/.8,0,1)};

/* A wind-up mouse. It zips onto the screen along the bottom, stops, turns, zips on
   until it runs down; knocked over, it rights itself. In the end it winds itself
   up and is off. */
thing('toy',(m,c)=>{const g=c(0x9b968f,.06),p=c(0xe7a0a0,.1);m.ball(.1,g,[-.02,.085,0],[1.35,.85,1]).ball(.062,g,[.105,.07,0],[1.45,.85,.9]);
  for(const z of[-1,1]){m.ball(.046,g,[.05,.16,z*.052],[.45,1,1]).ball(.032,p,[.068,.16,z*.052],[.3,.85,.85]);m.ball(.013,c(0x1d1a1a,.9),[.135,.1,z*.04])}
  m.ball(.017,p,[.2,.07,0]).turn([[.008,.16],[.008,.2]],c(0xcda349,1.2),[-.05,0,0],10);m.strip([[-.15,.05,0],[-.25,.035,.03],[-.34,.05,.08],[-.39,.1,.07],[-.38,.15,.03]],.007,c(0xb08a86,.1),[0,1,0])});
thing('key',(m,c)=>{const l=[];for(let i=0;i<=12;i++){const t=i/12*2*PI;l.push([.034+.011*Math.cos(t),.011*Math.sin(t)])}m.turn(l,c(0xcda349,1.2),[0,0,0],20)});
const toyKind={sudden:true,
  can:()=>{const f=b.floors[0];return f.b-f.a>9?.8:0},
  come(){const f=b.floors[0],from=b.at.x-f.a>f.b-b.at.x?-1:1,x=from>0?f.b+.6:f.a-.6;
    return{x,y:f.y,z:.1,yaw:from>0?PI:0,to:from>0?PI:0,v:4,wind:1,mode:'in',t:0,roll:0,rv:0,vx:0,key:0,stop:clamp(b.at.x+from*some(2.5,4),f.a+1,f.b-1),until:now+some(70,120)}},
  came:()=>'a wind-up mouse zipped onto the screen',
  may:()=>true,
  go(g){if(g.mode!=='out'){g.mode='wind';g.t=now+1.2;g.roll=0}},
  tick(g,dt){const f=b.floors[0],lo=f.a+.4,hi=f.b-.4,dir=Math.cos(g.yaw)>=0?1:-1;g.y=f.y;g.key+=dt*(['in','zip','out'].includes(g.mode)?14:g.mode==='wind'?32:0);
    const d=Math.atan2(Math.sin(g.to-g.yaw),Math.cos(g.to-g.yaw));g.yaw+=clamp(d,-dt*9,dt*9);
    if(g.mode==='in'){g.x+=dir*4*dt;if(dir*(g.x-g.stop)>=0){g.mode='pause';g.t=now+some(.6,1.4)}}
    else if(g.mode==='zip'){g.x+=Math.cos(g.yaw)*g.v*dt;g.wind-=dt*.014;if(g.x<lo||g.x>hi){g.x=clamp(g.x,lo,hi);g.to=g.x<=lo?0:PI}if(now>g.t){g.mode=g.wind<.12?'still':'pause';g.t=now+some(.5,1.5)}}
    else if(g.mode==='pause'&&now>g.t){if(Math.random()<.45)g.to=g.to?0:PI;g.mode='zip';g.v=some(2.6,4.2)*Math.max(.35,g.wind);g.t=now+some(.4,1.2)}
    else if(g.mode==='tumble'){g.x=clamp(g.x+g.vx*dt,lo,hi);g.vx*=1-Math.min(1,dt*3);g.roll+=g.rv*dt;if(Math.abs(g.roll)>=2*PI){g.roll=0;if(g.wind>.12){g.mode='zip';g.to=g.vx>0?0:PI;g.v=4.5*Math.max(.4,g.wind);g.t=now+some(.6,1)}else g.mode='still'}}
    else if(g.mode==='wind'&&now>g.t){g.mode='out';g.to=g.x-f.a<f.b-g.x?PI:0}
    else if(g.mode==='out'){g.x+=Math.cos(g.yaw)*6*dt;if(g.x<f.a-1||g.x>f.b+1)return false}
    // A paw on it, or the animal coming down on it: over it goes.
    if(!['out','in','wind'].includes(g.mode)&&now>(g.hit||0)+.5&&paws([g.x,g.y+.08,g.z],.34)){const s=Math.sign(g.x-b.x[12])||1;g.hit=now;g.caught=1;g.mode='tumble';g.vx=s*some(2,3.5);g.rv=s*some(10,14)}
    return true},
  where:g=>[g.x,g.y+.1,g.z],
  deed:'toy',
  pull:g=>g.mode==='out'||g.mode==='wind'?0:(.3+feel.play*.7)*(.3+T('play')*.9+T('bold')*.3)*(1-T('lazy')*.3)/(1+g.went*.5),
  says:g=>`- a wind-up toy mouse is ${g.mode==='still'?'lying still, run down':'zipping about'} at the bottom of the screen`,
  called:()=>'the toy mouse',
  spots(g,add){add('the toy mouse',g.x,b.floors[0])},
  parts(g,put){const c=Math.cos(g.yaw),s=Math.sin(g.yaw),F=[c,0,s],Z=[-s,0,c],r=g.roll,cr=Math.cos(r),sr=Math.sin(r),U=[Z[0]*sr,cr,Z[2]*sr],S=[Z[0]*cr,-sr,Z[2]*cr],shake=g.mode==='wind'?.01*Math.sin(now*70):0,
      o=[g.x+shake,g.y+.02*Math.abs(Math.sin(r)),g.z],m=1.25,f=F.map(v=>v*m),u=U.map(v=>v*m); // a little larger than life, to be seen
    put('toy',f,u,S.map(v=>v*m),o,1);
    const kc=Math.cos(g.key),ks=Math.sin(g.key),kF=F.map((v,i)=>(v*kc+S[i]*ks)*m),kS=S.map((v,i)=>(v*kc-F[i]*ks)*m);put('key',kF,kS,u,[0,1,2].map(i=>o[i]+u[i]*.235-f[i]*.05),1)},
  paint(g){return{r:[g.x-.9,g.y-.25,g.x+.9,g.y+.7],floors:[{g:g.y,l:[[g.x,g.z,.3,.85]]}],key:g.mode==='still'?'toy:'+g.x:null}},
  lively:g=>g.mode!=='still'};

/* A little bird. It flies in and sits on top of a window, or on the bottom of the
   screen; it hops about, pecks, looks around and sings. Too close, and it is off,
   to another place or away. */
const songbird=(back,front,beak)=>(m,c)=>{const g=c(back,.25);m.ball(.15,g,[0,.2,0],[1.3,.95,.95]).ball(.11,c(front,.15),[-.06,.15,0],[1.1,.8,.8]).ball(.105,g,[-.19,.3,0]).ball(.07,g,[.22,.24,0],[1.3,.35,.9]);
  m.turn([[.035,0],[0,.075]],c(beak,.3),[0,0,0],12,1,q=>[-.28-q[1],.3+q[0],q[2]]);for(const z of[-1,1])m.ball(.02,c(0x15131a,.8),[-.24,.33,z*.075])};
thing('robin',songbird(0x7b6a58,0xe0773d,0x4a3b2e));thing('rwing',(m,c)=>{m.ball(.16,c(0x6a5a48,.2),[0,0,.13],[1,.14,.85])});
thing('legs',(m,c)=>{const k=c(0x8a6a55,.2);for(const z of[-1,1])m.strip([[0,0,z*.035],[.01,.12,z*.035]],.007,k,[0,0,1])});
// Somewhere to sit: the top of a window, or the bottom of the screen; not too near the animal.
function perch(away=0){const l=b.floors.filter(f=>!f.step&&f.b-f.a>1.6),c=[];
  for(const f of l)for(let i=0;i<4;i++){const x=some(f.a+.5,f.b-.5),d=Math.abs(x-b.at.x);if(d<3.6&&Math.abs(f.y-b.at.y)<1||d>10||away&&Math.sign(x-b.at.x)!==away)continue;c.push([{x,y:f.y,id:f.id,dx:x-f.a},f.id?2:1])}
  return weigh(c)}
function flyTo(g,to,T){const a=[...g.p],d=[to[0],to[1],to[2]??0];g.flight={a,d,c:[(a[0]+d[0])/2,Math.max(a[1],d[1])+1.6,(a[2]+d[2])/2],t0:now,T};g.mode='fly';g.face=d[0]>a[0]?1:-1}
const birdKind={
  can:()=>{const h=hour();return h>=6&&h<20?.9:0},
  come(){const p=perch();if(!p)return null;const from=pick([-1,1]),x=from>0?X(scr.x+scr.w)+1:X(scr.x)-1;
    const g={p:[x,p.y+3.2,-.3],perch:p,ph:0,face:-from,act:now+1.5,scared:0,until:now+some(50,100)};flyTo(g,[p.x,p.y,0],1.8);return g},
  came:()=>'a little bird flew in',
  may:g=>g.mode!=='fly',
  go(g){const s=g.p[0]>b.at.x?1:-1;g.perch=null;flyTo(g,[s>0?X(scr.x+scr.w)+2:X(scr.x)-2,g.p[1]+4,-.3],1.6)},
  tick(g,dt){const p=g.p;g.ph+=dt;
    if(g.mode==='fly'){const q=g.flight,u=clamp((now-q.t0)/q.T,0,1),e=1-(1-u)*(1-u);for(let i=0;i<3;i++)p[i]=(1-e)*(1-e)*q.a[i]+2*(1-e)*e*q.c[i]+e*e*q.d[i];
      if(u>=1){if(!g.perch)return false;g.mode='perch';g.act=now+some(.6,1.4)}}
    else{const f=b.floors.find(q=>q.id===g.perch.id&&!q.step&&g.perch.dx>=-.2&&g.perch.dx<=q.b-q.a+.2);
      if(!f){bye();return true} // the window it sat on went
      if(g.hop){const u=clamp((now-g.hop.t0)/.22,0,1);g.perch.dx=g.hop.from+g.hop.dx*u;p[1]=f.y+.16*Math.sin(u*PI);if(u>=1)g.hop=null}else p[1]=f.y;
      g.perch.dx=clamp(g.perch.dx,.25,f.b-f.a-.25);p[0]=f.a+g.perch.dx;p[2]=0;
      if(now>g.act){g.act=now+some(.7,2.2);const n=weigh([['hop',1],['peck',1.2],['turn',.6],['sing',.5]]);
        if(n==='hop'){const dx=some(.2,.45)*(Math.random()<.7?g.face:-g.face);g.face=Math.sign(dx);g.hop={t0:now,from:g.perch.dx,dx}}
        else if(n==='peck')g.peck=now;else if(n==='turn')g.face=-g.face;else{g.sing=now;host.emote?.('♪',[(p[0]-cam)*S,-(p[1]+.75)*S])}}
      // Too close, or coming at it through the air: off.
      const d=Math.abs(b.at.x-p[0]),same=Math.abs(b.at.y-p[1])<.5;
      if(same&&d<(w.posture==='low'?1.9:2.7)||b.flying()&&hyp(b.at.x-p[0],b.at.y-p[1])<3.4){g.scared++;if(g.scared<2&&now<g.until-10){const q=perch(p[0]>b.at.x?1:-1);if(q){g.perch=q;flyTo(g,[q.x,q.y,0],1.3);return true}}bye()}}
    return true},
  where:g=>[g.p[0],g.p[1]+.25,g.p[2]],
  deed:'bird',
  pull:g=>g.mode!=='perch'?0:(.35+feel.look*.5+feel.play*.3)*(.4+T('curious')*.6+T('bold')*.3)/(1+g.went*.7),
  says:g=>`- a little bird ${g.mode==='perch'?`is sitting ${g.perch.id?`on top of the ${b.floors.find(f=>f.id===g.perch.id)?.app||'a'} window`:'at the bottom of the screen'}`:'is flying about'}`,
  called:()=>'the bird',
  spots(g,add){if(g.mode!=='perch')return;const f=b.floors.find(q=>q.id===g.perch.id&&!q.step);if(f)add('the bird',g.p[0],f)},
  parts(g,put){const p=g.p,fly=g.mode==='fly',f=g.face,pk=g.peck&&now-g.peck<.5?-.55*Math.abs(Math.sin((now-g.peck)/.5*2*PI)):0,th=fly?0:.3+pk,c=Math.cos(th),s=Math.sin(th),
      F=[-f*c,-s,0],U=[-f*s,c,0],Z=[0,0,-f],o=fly?p:[p[0],p[1]+.06,p[2]],sum=(a,x,e,y)=>a.map((v,i)=>v*x+e[i]*y); // turned to face its way; sitting up, or down to peck
    put('robin',F,U,Z,o,1);if(!fly)put('legs',[1,0,0],[0,1,0],[0,0,1],p,1);
    const t=fly?.9*Math.sin(now*28)-.25:1.25,wc=Math.cos(t),ws=Math.sin(t),at=[0,1,2].map(i=>o[i]+U[i]*.27+F[i]*.02);
    put('rwing',F,sum(U,wc,Z,ws),sum(Z,wc,U,-ws),at,1);put('rwing',F,sum(U,wc,Z,-ws),sum(Z,-wc,U,-ws),at,1)},
  paint(g){const p=g.p,f=g.mode==='fly'?below(p[0],p[1]):{y:p[1]},h=p[1]-f.y;
    return{r:[p[0]-.9,f.y-.3,p[0]+.9,p[1]+.9],floors:h<3?[{g:f.y,l:[[p[0],p[2],.2+h*.05,.8*Math.exp(-h*.6)]]}]:[],key:null}},
  lively:g=>g.mode==='fly'||!!g.hop};

const GUESTS={steps:stepsKind,box:boxKind,flutter:flutterKind,sun:sunKind,toy:toyKind,bird:birdKind};

/* What it does with them. */
// Steps came out: up them, and down again. How high it means to go, what it does on
// each step and how it comes down are its own, from who it is and how it feels.
function*stairs(){
  const path=()=>steps.filter(s=>s.open),bold=T('bold');let l=path();if(!l.length)return;
  const dare=clamp(.2+bold*.6+T('curious')*.3+feel.play*.25-T('lazy')*.25+some(-.25,.25),.1,1),goal=Math.max(0,Math.ceil(dare*l.length)-1),v=(feel.play>.6||T('play')>.65?3.2:2.4)*some(.9,1.1);
  note('you went to the steps on the wall');
  if(!on()?.step){const s=l[0];yield*reach({x:(s.a+s.b)/2,y:s.y,id:s.id},v>3?'trot':'walk');if(!on()?.step)return} // to the first, from wherever it is
  for(let k=0;k<16;k++){l=path();const at=on()?.step,i=l.indexOf(at);if(!at||i<0||i>=goal||flight?.shut)break;
    let j=i+1;if(j<goal&&Math.random()<bold*.4&&Math.abs(l[j+1].y-b.at.y)<4.2)j++; // the next, or, if it dares, the one after
    const f=b.floors.find(q=>q.step===l[j]);if(!f)break;
    if(!(yield*hop(f,v))){if(Math.random()<bold*.7)continue;break} // missed: a bold one tries again
    felt('stairs');if(j<goal)yield*linger()}
  const at=on()?.step;if(!at)return;if(flight)flight.went++;
  note(path().every(s=>s.y<=at.y+.01)?'you went up to the highest of the steps':'you went some way up the steps');
  yield*stay();
  if(!flight?.shut&&Math.random()<.2+T('lazy')*.3+T('bold')*.2)return; // it stays up there: it comes down later, or when they fold
  yield*down(v)}
// A moment on a step on the way: on at once, or a look around, or down, or at them.
function*linger(){const n=weigh([['on',.5+T('play')*.6+feel.play*.4],['look',.3+T('curious')*.6],['down',.15+(1-T('bold'))*.6],['you',.1+T('warm')*.5],['sniff',.1+T('curious')*.25]]);
  if(n==='on')yield*wait(some(.2,.5));
  else if(n==='look'){hold('sit');yield*watch(some(1.2,3))}
  else if(n==='down'){hold('stand',{ear:[.1,0]});aim=eye(.3,-4);w.nod=-.25;yield*wait(some(.8,1.6));w.nod=0;aim=null}
  else if(n==='you'){hold('sit',{smile:.4});you();aim=person();slow=1;yield*wait(some(1,2));aim=null}
  else yield*sniff()}
// Up where it meant to go: it looks around, and may settle in.
function*stay(){hold('sit');you(some(.6,1.1));yield*watch(some(3,6));
  const n=weigh([['look',.3+T('curious')*.4],['loaf',.1+feel.rest*.7+T('lazy')*.5],['wash',feel.groom*.8],['you',.15+T('warm')*.5+bond()*.4],['nap',feel.rest>.55?feel.rest*(.3+T('lazy')):0],['call',.1+T('bold')*.3]]);
  if(n==='loaf')yield*loaf(some(6,14));else if(n==='wash')yield*wash();else if(n==='nap')yield*nap(some(20,60));
  else if(n==='you'){hold('sit',{smile:.6});you(1.1);aim=person();slow=1;yield*wait(2);aim=null}
  else if(n==='call'){hold('stand',{tail:1.4,smile:.6,ear:[.05,0]});you(1);aim=person();say('trill');yield*wait(1.4);aim=null}
  else yield*watch(some(2,4))}
// Down again: a step at a time, or, the bolder it is, in fewer and bigger leaps.
function*down(v=2.6){
  for(let k=0;k<16;k++){const at=on();if(!at?.step)return;
    const under=b.floors.filter(f=>!f.step&&f.y<at.y-.3&&f.a<b.at.x+3&&f.b>b.at.x-3).sort((f,g)=>g.y-f.y)[0]||b.floors[0],dare=1.8+T('bold')*3.4,
      lower=b.floors.filter(f=>f.step&&f.y<at.y-.3&&f.y>under.y+.3),near=f=>Math.abs((f.a+f.b)/2-b.at.x)+(at.y-f.y)*.5,
      f=at.y-under.y<dare||!lower.length?under:lower.sort((p,q)=>near(p)-near(q))[0];
    if(!(yield*hop(f,v))&&k>2){const e=b.at.x-at.a<at.b-b.at.x,d=1.6+(at.y-under.y)*.3;yield*go(e?at.a+.9:at.b-.9,2);yield*jump(e?at.a-d:at.b+d,under.y,.35);return}}} // it can't find its way: off the nearer end
// They are folding away under it: it comes down.
function*descend(){hold('stand',{ear:[.5,-.1]});aim=eye(0,-3);yield*wait(.5);aim=null;yield*down(3.2);yield*sit(2)}

// The box: to it, a look and a sniff, and in, if it likes it. In it, what it does there is its own.
function*boxed(){const g=guest;if(g?.kind!=='box'||!g.landed||g.leaving&&!inBox())return;
  if(!inBox()){const s=b.at.x<g.x?-1:1,[lo,hi]=limits();yield*go(clamp(g.x+s*1.75,lo,hi),T('play')>.6?3:2.2);if(guest!==g||g.leaving)return;
    side(g.x>b.at.x,.4);hold('stand',{ear:[.05,0],pupil:.9});aim=[g.x,g.y+BOX.h,BOX.z];yield*wait(some(.5,1));
    if(Math.random()<.4+T('curious')*.4)yield*sniff();
    if(!g.went&&Math.random()<.35-T('bold')*.3){hold('sit');yield*eyeOn(g,some(2,4));g.went++;return} // not yet: it looks at it first
    yield*into(g);if(!inBox())return;felt('box');g.went++;note('you got into the box')}
  const stay=now+some(15,35)*(1+T('lazy')*.8+feel.rest*.8);
  while(now<stay&&inBox()&&guest===g){
    const n=weigh([['look',.4+T('curious')*.4],['peek',.25+T('play')*.6+feel.play*.3],['loaf',.15+feel.rest*.6+T('lazy')*.4],['nap',feel.rest>.5?feel.rest*(.4+T('lazy')):0],['you',.1+T('warm')*.5+bond()*.3],['wash',feel.groom*.5]]);
    if(n==='look'){hold('sit');you(some(.7,1.2));yield*watch(some(3,6))}
    else if(n==='peek')yield*peek();
    else if(n==='loaf')yield*loaf(some(6,12));
    else if(n==='nap'){yield*nap(some(20,50));break}
    else if(n==='you'){hold('sit',{smile:.6});you(1.1);aim=person();slow=1;yield*wait(2);aim=null}
    else yield*wash()}
  if(inBox())yield*outOf(g)}
// In, over its front: turned a little into the screen, and down inside.
function*into(g){hold('stand');yield*jump(clamp(b.at.x,g.x-.08,g.x+.08),g.y,1.2,true,BOX.z)} // at its middle: a leap lands a little short
function*outOf(g){const s=b.at.x<g.x?-1:1,[lo,hi]=limits(),a=clamp(g.x+s*1.9,lo,hi),c=clamp(g.x-s*1.9,lo,hi),x=Math.abs(a-g.x)>1.5?a:c;
  yield*jump(x,g.y,1.15,true,0);hold('stand');yield*wait(.2); // over the front, and down softly: a bounce would take it back in
  const[l2,h2]=limits();yield*go(clamp(x+(x<g.x?-1:1)*some(.6,1.4),l2,h2),1.6)} // and a step or two away, back on its line
// Down in it, only its ears and eyes over the edge: watching, and a paw out at what comes near.
function*peek(){hold('low',{ear:[.02,0],pupil:1,sway:.25,beat:1.8});you(some(.4,.9));const t=now+some(3,6);
  while(now<t&&inBox()){aim=now-mouse.at<5&&mouse.x>-1e4?pointer():person();if(mouse.d<2&&now-mouse.at<2){yield*bat(pointer,2);hold('low',{ear:[.02,0],pupil:1})}yield}
  hold('sit',{pupil:.9});yield*wait(.4);aim=null}
// A butterfly: eyes on it, and, if it can't help itself, paws and leaps after it.
// When it sits down on its head, it keeps very still.
function*flutter(){const g=guest;if(g?.kind!=='flutter')return;g.went++;
  for(let k=0,n=2+Math.round(T('play')*2+feel.play*2);k<n&&guest===g&&!g.leaving;k++){const q=g.p,d=q[0]-b.at.x,up=q[1]-b.at.y;
    if(g.rest?.on==='cat'){hold(w.posture==='loaf'?'loaf':'sit',{ear:[.4,-.1],pupil:.95,sway:.05,beat:.3});const t=now+12;while(guest===g&&g.rest?.on==='cat'&&now<t){aim=g.p;if(Math.random()<.004)slow=1;yield}felt('flutter');continue}
    if(Math.abs(d)<1.5&&up<1.8){side(d>0,.6);yield*bat(()=>g.p,3);continue}
    if(roam&&Math.abs(d)<3.4&&up>.8&&up<3.2&&Math.random()<T('bold')*.6+feel.play*.5){yield*leapAt(g);continue}
    if(roam&&g.rest&&Math.abs(d)<6&&Math.random()<.5+T('play')*.4){yield*stalk(()=>g.p);continue}
    if(roam&&Math.abs(d)>2.5&&Math.random()<.4+T('play')*.4){const[lo,hi]=limits();yield*go(clamp(q[0]-Math.sign(d)*1.4,lo,hi),2.8);continue}
    hold(w.posture==='loaf'?'loaf':'sit',{ear:[.02,0],pupil:.95});yield*eyeOn(g,some(2,4))}
  felt('flutter');feel.play-=.25;feel.look-=.2;aim=null}
// Up at it, paws out.
function*leapAt(g){const q=g.p,[lo,hi]=limits();side(q[0]>b.at.x,.12);hold('coil',{ear:[.02,0],pupil:1,sway:.3,beat:2});aim=q;w.quick=true;yield*wait(.35);
  b.hurry=true;w.posture='fly';b.leap(clamp(q[0]-(q[0]>b.at.x?.35:-.35),lo,hi),b.at.y,clamp(q[1]-b.at.y-.9,.5,2.2));yield*wait(.1);
  while(b.flying()){const p=guest===g?g.p:q;aim=p;for(const i of[0,1]){const cx=b.x[9],cy=b.x[10],dx=p[0]-cx,dy=p[1]-cy,l=Math.max(1,hyp(dx,dy)/.68);w.reach[i]=[cx+dx/l,cy+dy/l,b.x[11]+(i?.15:-.15)]}if(b.vy<-3)w.posture='fall';yield}
  w.reach=[null,null,null,null];w.posture='stand';aim=null;yield*wait(.3);b.hurry=false}
// The patch of sun: into it, down on its side or in a loaf, eyes half shut; after it when it moves on.
function*bask(){const g=guest;if(g?.kind!=='sun'||g.leaving)return;const at=()=>{const[lo,hi]=limits();return clamp(g.x+g.dir*.4,lo,hi)};
  yield*go(at(),2.2);if(guest!==g||g.leaving)return;felt('sun');g.went++;note('you lay down in the patch of sun');
  const end=now+some(30,70)*(1+T('lazy')*.8+feel.rest*.6),pose=weigh([['side',.3+T('lazy')*.6+T('warm')*.3],['loaf',.4+feel.rest*.3],['curl',feel.rest>.45?.4+T('lazy')*.5:.05]]);
  while(now<end&&guest===g&&!g.leaving){
    if(Math.abs(b.at.x-g.x)>g.len/2-.5){hold('stand');yield*wait(.3);yield*go(at(),1.6)} // it moved on: after it
    if(pose==='side'){side(right(),.25);hold('side',{lid:.2,sway:.1,beat:.35,ear:[.55,-.1]});w.tilt=right()?-.45:.45}
    else if(pose==='loaf'){hold('loaf',{lid:.25,sway:.04,beat:.3});you(some(.6,1))}
    else{hold('curl',{lid:0,sway:.02,beat:.25,ear:[.5,-.15]});side(right(),.5);asleep=true}
    const t=now+some(8,16);while(now<t&&guest===g&&!g.leaving&&Math.abs(b.at.x-g.x)<g.len/2-.4){if(Math.random()<.004)slow=1;feel.rest=Math.max(0,feel.rest-.0008);yield}
    asleep=false;w.tilt=0;if(pose!=='curl'&&guest===g&&Math.random()<.15+T('play')*.3){hold('sit',{pupil:.9,ear:[.05,0]});yield*motes(g)}}
  asleep=false;w.tilt=0;
  if(guest!==g||g.leaving){hold('sit',{ear:[.2,0]});aim=[g.x-3,g.y+5,-1];yield*wait(1.6);aim=null} // where did it go?
  yield*stretch()}
// Paws at the dust turning in the light.
function*motes(g){for(let k=0;k<3&&guest===g;k++){const m=pick(g.motes),at=()=>{const p=motePos(g,m);return[p[0],Math.min(p[1],b.at.y+1.4),0]};side(at()[0]>b.at.x,.5);yield*bat(at,2)}}
// The wind-up mouse: stalked, sprung on, swatted; a shy one keeps its distance.
function*toy(){const g=guest;if(g?.kind!=='toy')return;g.went++;
  for(let k=0,n=2+Math.round(T('play')*3+feel.play*2);k<n&&guest===g&&!['out','wind'].includes(g.mode);k++){const d=g.x-b.at.x;
    if(!k&&T('bold')<.35&&Math.random()<.6)yield*wary(g);
    else if(Math.abs(d)<1.3){side(d>0,.5);yield*bat(()=>[g.x,g.y+.1,g.z],2)}
    else if(roam&&Math.random()<.55+T('play')*.3)yield*stalk(()=>[g.x,g.y,g.z]);
    else if(roam){const[lo,hi]=limits();yield*go(clamp(g.x-Math.sign(d),lo,hi),4.5)}
    else{hold('sit');yield*eyeOn(g,some(2,3))}
    if(g.caught&&!g.told){g.told=1;felt('toy');note('you caught the wind-up mouse')}
    yield*wait(some(.2,.6))}
  feel.play-=.3;aim=null}
// Too strange: ears back and its tail big, from where it is.
function*wary(g){side(g.x>b.at.x,.4);hold('low',{ear:[1,-.4],pupil:1,sway:.3,beat:2.4});to.puff=.4;yield*eyeOn(g,some(1.5,3));to.puff=0;hold('sit',{ear:[.5,-.2]});yield*eyeOn(g,some(1.5,3))}
// A bird: eyes on it, the jaw going; a bold one creeps up on it, and it is gone.
function*birdie(){const g=guest;if(g?.kind!=='bird')return;g.went++;
  hold(w.posture==='loaf'?'loaf':'sit',{ear:[.02,0],pupil:1});w.quick=true;yield*eyeOn(g,.6);say('mew');yield*chatter(g,some(1.5,3));
  const dare=T('bold')*.6+T('play')*.4+feel.play*.3+some(-.2,.2);
  if(dare<.5||!roam||g.mode!=='perch'){yield*eyeOn(g,some(3,6));if(guest===g)yield*chatter(g,1.2);felt('bird');return}
  const f=b.floors.find(q=>q.id===g.perch?.id&&!q.step);
  if(f&&Math.abs(f.y-b.at.y)>.3&&route(f))yield*reach({x:clamp(g.p[0]+(b.at.x<g.p[0]?-2.6:2.6),f.a+1,f.b-1),y:f.y,id:f.id},'creep');
  if(guest===g&&g.mode==='perch')yield*stalk(()=>g.p);
  felt('bird');hold('sit',{ear:[.1,0],pupil:.9});if(guest===g)yield*eyeOn(g,some(2,3))}
// The chatter a bird gets from a cat that can't get at it: its jaw going, fast.
function*chatter(g,s){const t=now+s;while(now<t&&guest===g){aim=kindOf(g).where(g);to.mouth=.16+.14*Math.sin(now*34);yield}to.mouth=0}

/* Zoomies, a game the person starts (from the menu, or by asking it). It runs
   along the bottom of the screen and they make it jump (Space, ↑ or a click;
   held, higher) and duck (↓; in the air, down faster) past what comes: a
   cucumber, a box it may also land on, a pile of boxes to climb, a robot vacuum
   on its rounds, birds high and low, and fish to catch. Faster and faster, until
   it runs into something. The world goes by under it: it stays where it started
   on the screen, while its body really runs, jumps and falls. Points: ten for
   every metre, and more for each thing it gets past, each box it lands on and
   each fish it catches. Its best stays in its soul. */
const KIND={cucumber:{w:.8,h:.27},box:{w:1.1,h:.88,top:1},tower:{w:1.1,h:1.76,top:1},vacuum:{w:1.24,h:.36,vx:-2.4},bird:{w:.64,h:.36,vx:-1.7},fish:{w:.4,h:.3,treat:1}};
const WHAT={cucumber:'a cucumber',box:'a box',tower:'a pile of boxes',vacuum:'a robot vacuum',bird:'a bird'};
const HIT=[0,1,2,3,4,7,8,11,12,15,16,19,20]; // what it runs into things with: body, head, lower legs; not its tail
let thingN=0;
const score=()=>game&&{phase:game.phase,stage:game.stage,pts:game.pts||0,m:Math.floor(game.dist||0),fish:game.fish||0,best:soul?.score||0,record:!!game.record,what:game.what||'',lap:game.lap||0};
// Points where they were won, over the thing.
const mark=(s,o)=>host.emote?.(s,[(o.x-cam)*S,-(o.y+(o.bob||0)+o.h+.45)*S],'pts');
function zoomies(){if(game||!placed)return false;fold();game={phase:'come',dist:0,fish:0,things:[]};asleep=false;start('come');return true}
// Down to the bottom of the screen, where there is room to run; there the stage comes out.
function*come(){
  if(on()?.step)yield*down(3);
  const f0=b.floors[0];if(b.at.y>f0.y+.3){yield*reach({x:clamp(b.at.x,f0.a+1,f0.b-1),y:f0.y,id:0},'trot');if(b.at.y>f0.y+.3)yield*jump(b.at.x,f0.y,.3)}
  const t=now+3;while((b.flying()||b.mode!=='ground')&&now<t)yield;
  if(game?.phase!=='come')return;
  const W=Math.round(Math.min(scr.w-24,S*15)),H=Math.round(S*5.4),lead=S*2.6,x=Math.round(clamp(b.at.x*S-lead,scr.x+12,scr.x+scr.w-W-12)),y0=b.floors[0].y,floor=Math.round(-y0*S);
  Object.assign(game,{phase:'ready',y0,line:(x+lead)/S,stage:{x,y:floor-H,w:W,h:H,floor},floors:[{a:-1e9,b:1e9,y:y0,id:0}]});
  world();host.game?.(score());yield*anew()}
// To the start, facing the way it will run: low, its hind end wiggling, eyes ahead.
function*anew(){yield*go(game.line,2.8);side(true,.12);hold('low',{pupil:1,ear:[.05,0],sway:.3,beat:2.2});w.quick=true;
  for(;;){aim=[b.at.x+5,b.at.y+.4,0];const t=now+some(1.2,2.2);while(now<t){w.yaw=.12+.06*Math.sin(now*19);yield}w.yaw=.12;yield*wait(some(.6,1.5))}}
function begin(){const g=game;if(g?.phase!=='ready')return;cam=0;
  Object.assign(g,{phase:'run',speed:7,top:12.5,x0:b.at.x,home:b.at.x,next:b.at.x+15,ahead:(g.stage.x+g.stage.w)/S-b.at.x+1.6,behind:b.at.x-g.stage.x/S+2.5,
    dist:0,fish:0,pts:0,bonus:0,lap:0,things:[],record:false,what:'',press:0,lift:null,held:false,cut:false,duck:false,told:-1,toldAt:0,floors:[g.floors[0]]});
  b.floors=g.floors;deed=null;name='zoomies';asleep=false;hold('stand',{pupil:.95,ear:[.05,0],tail:.5,sway:.12,beat:2});w.quick=true;felt('game');say('trill');host.game?.(score())}
// What comes next, a little way past the end of the stage.
function lay(){const g=game,m=g.dist,v=g.speed,x=g.next,y=g.y0;let wide=0,at=v;
  const put=(kind,dx,dy=0,more={})=>{const k=KIND[kind],o={n:++thingN,kind,x:x+dx+k.w/2,y:y+dy,w:k.w,h:k.h,vx:k.vx||0,top:k.top,treat:k.treat,ph:Math.random()*6,bob:0,...more};
    g.things.push(o);if(o.top)g.floors.push({a:o.x-o.w/2+.04,b:o.x+o.w/2-.04,y:o.y+o.h,id:'box'+o.n,box:o});wide=Math.max(wide,dx+k.w)};
  const k=weigh([['cucumber',1],['pair',m>50?.45:0],['box',m>12?.8:.25],['tower',m>110?.4:0],['vacuum',m>35?.55:0],['bird',m>65?.75:0],['fish',.35]]);
  if(k==='cucumber')put('cucumber',0);
  else if(k==='pair'){put('cucumber',0);put('cucumber',1)}
  else if(k==='box'){put('box',0);if(Math.random()<.45)put('fish',.35,KIND.box.h+1.15)}
  else if(k==='tower'){put('box',0);put('tower',1.1);if(Math.random()<.6)put('fish',1.45,KIND.tower.h+.95)}
  else if(k==='vacuum'){put('vacuum',0);at=v-KIND.vacuum.vx}
  else if(k==='bird'){const lv=weigh([['low',1],['mid',m>90?1.2:.6],['high',.7]]);put('bird',0,lv==='low'?.32:lv==='mid'?1.12:1.95);at=v-KIND.bird.vx}
  else put('fish',0,some(1.1,1.9));
  // Room to land, and to jump again: more at first, less the further it runs.
  g.next=x+wide+at*(.9+Math.random()*1.2*Math.max(.4,1-m/1200))+1.4}
// What it ran into, if anything: on top of a box is standing, not running into it.
function struck(){for(const o of game.things){if(o.treat||o.until)continue;const L=o.x-o.w/2,R0=o.x+o.w/2,B=o.y+o.bob,T0=B+o.h;
    if(R0<b.at.x-2.6||L>b.at.x+2.6)continue;
    for(const i of HIT){const px=b.x[i*3],py=b.x[i*3+1],r=b.R[i]*(i<5?.8:.9);if(o.top&&py-r>T0-.14)continue;
      const cx=clamp(px,L,R0),cy=clamp(py,B,T0);if((px-cx)**2+(py-cy)**2<r*r)return{o,i}}}
  return null}
// One moment of a run.
function race(dt){const g=game;
  g.speed=Math.min(g.top,g.speed+dt*(g.speed<9?.12:.06));feel.play=Math.max(0,feel.play-dt*.02);feel.rest=Math.min(1,feel.rest+dt*.003); // from a trot to a gallop in a minute and a quarter; it plays itself out, and tires
  // A jump goes as soon as it can: now, or when its paws are down again. It springs at least as far as at a
  // gallop: slower, its long legs would come down on what it jumps over.
  if(g.press&&b.limp<=0&&!b.flying()&&b.mode==='ground'){if(now-g.press<.16){const h=1.6,t=2*Math.sqrt(2*h/39);w.posture='fly';b.leap(b.at.x+Math.max(b.speed,8.5)*t,b.at.y,h);g.lift=b.com()[1];g.cut=!g.held}g.press=0}
  const up=b.flying()||b.mode!=='ground';
  if(!up)g.lift=null;else if(g.lift!=null&&g.cut&&b.mode==='air'&&b.vy>5&&b.com()[1]-g.lift>.6){b.cut(5);g.cut=false} // let go early: a lower jump
  w.speed=g.speed;w.yaw=.1;b.hurry=true;w.posture=up?(b.mode==='air'&&b.vy<-2?'fall':'fly'):g.duck?'low':'stand';w.tail=up?1:.45;w.sway=.12;w.beat=2.2;
  while(g.next<b.at.x+g.ahead)lay();
  for(const o of g.things){if(o.vx)o.x+=o.vx*dt;o.ph+=dt;if(o.kind==='bird')o.bob=.08*Math.sin(o.ph*3);else if(o.treat&&!o.got)o.bob=.06*Math.sin(o.ph*2.5)}
  if(g.things.some(o=>o.x+o.w/2<b.at.x-g.behind)){g.things=g.things.filter(o=>o.x+o.w/2>=b.at.x-g.behind);g.floors=g.floors.filter(f=>!f.box||g.things.includes(f.box));b.floors=g.floors}
  const hit=struck();if(hit)return crash(hit);
  for(const o of g.things)if(o.treat&&!o.got){const cy=o.y+o.bob+o.h/2;if([4,2].some(i=>(b.x[i*3]-o.x)**2+(b.x[i*3+1]-cy)**2<.3)){o.got=now;o.until=now+.25;g.fish++;g.bonus+=50;mark('+50',o);say('mew')}}
  g.dist=(b.at.x-g.x0)/4; // a unit is a quarter of a metre
  for(const o of g.things)if(!o.treat&&!o.passed&&o.x+o.w/2<b.at.x-.5){o.passed=1;g.bonus+=o.kind==='tower'?40:25} // got past it
  const top=!up&&on()?.box;if(top&&!top.stood){top.stood=1;g.bonus+=30;mark('+30',top)} // on top of it
  g.pts=Math.floor(g.dist*10)+g.bonus;const lap=Math.floor(g.pts/1000);if(lap>g.lap){g.lap=lap;say('trill')} // every thousand, a trill
  if(g.pts!==g.told&&now-g.toldAt>.1||lap!==g.lapTold){g.told=g.pts;g.toldAt=now;g.lapTold=lap;host.game?.(score())}
  const o=g.things.filter(q=>!q.got&&q.x+q.w/2>b.at.x+.2).sort((p,q)=>p.x-q.x)[0]; // its eyes on what comes
  aim=o&&o.x-b.at.x<7?[o.x,o.y+o.bob+o.h*.6,0]:[b.at.x+6,b.at.y+.5,0];to.ear=[.05,0];to.pupil=.95;to.lid=1;to.mouth=g.speed>10?.1:0;
  cam=b.at.x-g.home}
function crash(hit){const g=game,o=hit.o;Object.assign(g,{phase:'over',at:now,what:o.kind});
  for(let i=0;i<b.N;i++)b.v[i*3]*=.45; // what it ran into takes most of its speed
  b.impulse(hit.i,-Math.min(g.speed,10)*.4,3,some(-.4,.4));b.collapse(.9);w.speed=0;b.hurry=false;w.reach=[null,null,null,null];aim=null;
  const m=Math.floor(g.dist);g.record=Soul.ran(soul,g.pts,m,g.fish);host.keep?.();
  note(`you played Zoomies with them: ${g.pts} points, ${m} m, and then you ran into ${WHAT[o.kind]}`);
  name='ouch';deed=ouch(o.kind,g.record);host.game?.(score())}
// It ran into something: it tumbles, gets up, and shows what it thinks of that.
function*ouch(what,best){to.ear=[1.1,-.45];to.pupil=1;const t=now;while((b.limp>0||b.flying()||b.mode!=='ground')&&now<t+4)yield;yield*wait(.3);
  if(best){yield*joy();hold('sit',{smile:.9});you(1.1);aim=person();yield*wait(1.5);aim=null;return}
  if(what==='cucumber'||what==='vacuum'){side(right(),.1);hold('arched',{ear:[1.2,-.6],pupil:1,sway:.25,beat:3});b.hurry=true;to.puff=1;say('hiss');yield*wait(1.3);to.puff=0;b.hurry=false} // the old fright
  else{host.emote('✦');hold('low',{ear:[1,-.4],lid:.5});const t2=now;while(now<t2+1.3){w.tilt=.15*Math.sin(now*4);w.nod=.08*Math.cos(now*4);yield}w.tilt=w.nod=0}
  hold('sit',{ear:[.5,-.2]});you(1.1);aim=person();yield*shake();yield*wait(1);aim=null}
// Again: what was in the way goes, and it walks back to the start.
function retry(){const g=game;if(g?.phase!=='over'||now-g.at<.7)return;
  for(const o of g.things){o.x-=cam;o.until??=now+.3}b.shift(-cam);cam=0;g.floors=[g.floors[0]];b.floors=g.floors;
  Object.assign(g,{phase:'ready',dist:0,fish:0,pts:0,bonus:0,lap:0,record:false,what:''});start('anew');host.game?.(score())}
function hush(){const g=game;if(g?.phase==='run'){g.phase='pause';g.paused=now;host.game?.(score())}}
function resume(){const g=game;if(g?.phase==='pause'){g.phase='run';g.press=0;g.held=false;host.game?.(score())}}
// Done: back to its own life where it stands, and a run cut short still counts.
function quit(){const g=game;if(!g)return;game=null;
  if(g.phase==='run'||g.phase==='pause'){const m=Math.floor(g.dist);if(g.pts>0){Soul.ran(soul,g.pts,m,g.fish);host.keep?.();note(`you played Zoomies with them: ${g.pts} points, ${m} m`)}}
  b.shift(-cam);cam=0;world();kits.forEach(c=>c.new=true);w.speed=0;b.hurry=false;deed=null;name='';then=null;start(feel.rest>.6?'loaf':pick(['wash','sit','stretch']));host.game?.({phase:'off'})}
function press(down){const g=game;
  if(!down){g.held=false;if(g.lift!=null)g.cut=true;return}
  if(g.phase==='ready')begin();else if(g.phase==='over')retry();else if(g.phase==='pause')resume();else if(g.phase==='run'){g.press=now;g.held=true}}
function duck(down){const g=game;if(g.phase!=='run')return;g.duck=down;if(down&&(b.flying()||b.mode!=='ground'))b.dive(6)}
// Soft shadows of what is on the ground, and fainter ones of what flies.
/* The land it runs through, behind the stage: the sky from day to dusk to night
   and dawn again the further it runs, a sun or a moon and stars, clouds, two lines
   of hills and the grass, each going by slower the further away it is. */
const SKY=[[0,[.45,.71,.92],[.86,.93,.97],[1,0,0]],[.42,[.45,.71,.92],[.86,.93,.97],[1,0,0]],[.52,[.36,.37,.64],[.97,.66,.46],[0,1,0]],[.6,[.05,.08,.19],[.16,.19,.36],[0,0,1]],
  [.86,[.05,.08,.19],[.16,.19,.36],[0,0,1]],[.94,[.51,.57,.83],[.99,.8,.64],[0,1,0]],[1,[.45,.71,.92],[.86,.93,.97],[1,0,0]]]; // where in a day it is, the sky at the top and at the bottom, and how much day, dusk and night
const LAND={far:[[.60,.77,.71],[.56,.47,.62],[.10,.14,.25]],near:[[.44,.64,.46],[.42,.36,.46],[.07,.11,.17]],grass:[[.55,.74,.41],[.52,.5,.4],[.1,.17,.13]],cloud:[[1,1,1],[1,.86,.82],[.5,.56,.72]]};
const hash=i=>{const x=Math.sin(i*127.1+311.7)*43758.5453;return x-Math.floor(x)};
function backdrop(st){const g=game,u=((g.dist||0)/800)%1,W=st.w/S,XL=X(st.x)+cam,y0=g.y0;
  let i=0;while(SKY[i+1][0]<u)i++;const[a0,t0,b0,w0]=SKY[i],[a1,t1,b1,w1]=SKY[i+1],e=ease(clamp((u-a0)/(a1-a0),0,1)),lerp=(p,q)=>p.map((v,k)=>v+(q[k]-v)*e),top=lerp(t0,t1),bot=lerp(b0,b1),wt=lerp(w0,w1);
  const tone=l=>[0,1,2].map(k=>l[0][k]*wt[0]+l[1][k]*wt[1]+l[2][k]*wt[2]),[day,dusk,nite]=wt,at=y=>bot.map((v,k)=>v+(top[k]-v)*(y+1)/2);
  const back=[{clip:1,strip:1,v:new Float32Array([-1,-1,0,...bot,1,1,-1,0,...bot,1,-1,1,0,...top,1,1,1,0,...top,1])}],sky=[],rx=S*.55/(st.w/2),ry=S*.55/(st.h/2);
  const disc=(cx,cy,r,c,a)=>{const q=[...c.map(v=>v*a),a];for(let k=0;k<24;k++){const p=k/24*2*PI,n=(k+1)/24*2*PI;sky.push(cx,cy,0,...q,cx+Math.cos(p)*rx*r,cy+Math.sin(p)*ry*r,0,...q,cx+Math.cos(n)*rx*r,cy+Math.sin(n)*ry*r,0,...q)}};
  if(nite>.01){for(let k=0;k<44;k++){const x=hash(k)*2-1,y=hash(k+99)*1.1-.1,s=hash(k+7)<.15?1.6:1,a=nite*(.55+.45*Math.sin(now*(1+hash(k+3)*2)+k)),dx=s/(st.w/2),dy=s/(st.h/2),q=[a,a,a*.95,a];
      sky.push(x-dx,y,0,...q,x,y+dy,0,...q,x+dx,y,0,...q,x-dx,y,0,...q,x+dx,y,0,...q,x,y-dy,0,...q)}
    disc(-.55,.5,1,[.94,.93,.86],nite);disc(-.49,.57,.9,at(.57),nite)} // the moon, and the sky over most of it
  if(day+dusk>.01)disc(.55,.5-(1-day)*.75,1,[1,.96*(.7+.3*day),.82*(.5+.5*day)],Math.min(1,(day+dusk)*1.4)); // the sun, going down as the day goes
  if(sky.length)back.push({clip:1,v:new Float32Array(sky)});
  const P=W+6,cl=[];for(let k=0;k<5;k++){const x=XL-3+((hash(k+40)*P-cam*.08)%P+P)%P,y=y0+3.2+hash(k+50)*1.5,s=.8+hash(k+60)*.6;cl.push([x,y,1.1*s,1.2],[x+.9*s,y+.12,.85*s,1.1],[x-.8*s,y-.05,.75*s,1],[x+.2*s,y+.32*s,.75*s,1])}
  const mid=[],hills=(p,c,f)=>{const v=[],lo=c.map(k=>k*.93),hi=c.map(k=>Math.min(1,k*1.05));for(let x=-.6;x<=W+.85;x+=.25)v.push(XL+x,y0-.6,0,...lo,1,XL+x,y0+f(x+cam*p),0,...hi,1);mid.push({strip:1,v:new Float32Array(v)})};
  hills(.15,tone(LAND.far),s=>1.5+.5*Math.sin(s*.31)+.3*Math.sin(s*.73+1.3)+.14*Math.sin(s*1.7+.4));
  hills(.4,tone(LAND.near),s=>.75+.35*Math.sin(s*.47+2)+.2*Math.sin(s*1.13)+.1*Math.sin(s*2.3+1));
  const gr=tone(LAND.grass),v=[],Z0=-2.8,Z1=.6,B=.9; // the grass goes by with it, in bands
  for(let k=Math.floor(cam/B)-1;k*B-cam<W+1;k++){const a=XL+k*B-cam,c=k%2?gr:gr.map(q=>q*.95),q=(x,z)=>[x,y0,z,...c,1];v.push(...q(a,Z1),...q(a+B,Z1),...q(a+B,Z0),...q(a,Z1),...q(a+B,Z0),...q(a,Z0))}
  for(let k=Math.floor(cam/1.3)-1;k*1.3-cam<W+1;k++){const x=XL+k*1.3-cam+hash(k)*.8,z=Z0+.15+hash(k+5)*.5,c=gr.map(q=>q*.78),h=.14+hash(k+9)*.1;
    for(const d of[-.05,0,.05])v.push(x+d-.025,y0,z,...c,1,x+d+.025,y0,z,...c,1,x+d*2.2,y0+h,z,...c,1);
    if(hash(k+13)<.3){const f=hash(k+17)<.5?[.98,.96,.9]:[.98,.84,.36],r=.035;v.push(x-r,y0+h,z,...f,1,x+r,y0+h,z,...f,1,x,y0+h+r*1.6,z,...f,1)}}
  mid.push({v:new Float32Array(v)});
  return{back,walls:[{g:0,c:[...tone(LAND.cloud),.85*day+.6*dusk+.3*nite],l:cl}],mid,key:g.phase==='run'?null:'stage:'+g.phase+':'+cam.toFixed(3)}}
const shades=()=>game.things.filter(o=>!o.until&&!o.treat).map(o=>[o.x,0,o.kind==='bird'?.3:o.w*.5,(o.kind==='bird'?.5:.9)*Math.exp(-(o.y-game.y0)*.9)]).sort((p,q)=>Math.abs(p[0]-b.at.x)-Math.abs(q[0]-b.at.x)).slice(0,9);

const DEEDS={sit,wash,scratch,stretch,yawn:stretch,loaf,nap,flop,roll,chase:circle,zoom,walk,climb,play,type,sniff,joy,hello,ask,nag,fret,ready,thanks,notice,stopped,puzzled,huff,purr,dizzy,dance,heed,stairs,descend,down,box:boxed,out:function*(){if(inBox())yield*outOf(guest)},flutter,bask,toy,bird:birdie,come,anew,look:function*(){yield*sit(3)},run:zoom,
  leap:function*(){const[lo,hi]=limits();yield*jump(clamp(b.at.x+(right()?1:-1)*some(1.5,3),lo,hi),b.at.y,some(.6,1.2))},hunt:function*(){yield*stalk(pointer)},bat:function*(){side(pointer()[0]>b.at.x,.6);yield*bat(pointer,4)}};
/* Its own will. When the person lets it think and it has a brain, now and then
   it asks what it wants to do next, and gets back a thought and a few moves: the
   things its body knows, at places it named itself. The body does them with its
   own physics; a hand, a fall or the person leaving breaks a plan off, as any
   deed. Without a brain it lives by its habits above. */
let mayThink=false,asking=0,thoughtAt=-1e3,due=some(20,60),spots=new Map,tone=null;
const GAIT={walk:2.2,trot:3.4,creep:1.1,run:5.5},POSE={sit:'sit',loaf:'loaf',lie:'side',curl:'curl',crouch:'low',stand:'stand',beg:'beg',bow:'bow'};
const MOOD={happy:{smile:.7,ear:[.1,0],tail:1.4},curious:{ear:[.02,0],pupil:.9},alert:{ear:[0,0],pupil:1},annoyed:{ear:[1.1,-.5],pupil:.35,lid:.6},sleepy:{lid:.3,ear:[.6,-.2]},playful:{pupil:1,ear:[.05,0],sway:.4,beat:2},calm:{lid:.75,ear:[.3,0]}};
const SKILL={wash:'wash',stretch:'stretch',scratch:'scratch',yawn:'yawn',chase_tail:'chase',roll:'roll',play:'play',sniff:'sniff',nap:'nap',zoom:'zoom',dance:'dance',type:'type',flop:'flop',greet:'hello'},ROAMING=new Set(['zoom','play','chase']);
// The places it can name: the bottom of the screen, and the tops of windows it can stand on.
function places(){const m=new Map,f0=b.floors[0],seen={};const add=(n,x,f,more)=>{if(!m.has(n))m.set(n,{x:clamp(x,f.a+1,f.b-1),id:f.id,y:f.y,...more})};
  [['left',f0.a+1.5],['middle',(f0.a+f0.b)/2],['right',f0.b-1.5]].forEach(([n,x])=>add(`the bottom of the screen, ${n}`,x,f0));
  b.floors.filter(f=>f.id&&!f.step&&f.b-f.a>2.2&&route(f)).slice(0,12).forEach(f=>{const a=f.app||'a';seen[a]=(seen[a]||0)+1;add(`the top of the ${a} window${seen[a]>1?' ('+seen[a]+')':''}`,(f.a+f.b)/2,f)});
  if(guest)kindOf(guest).spots?.(guest,add); // and whatever came onto the screen
  return m}
const target=at=>at==='you'?person:at==='pointer'?pointer:at==='up'?()=>eye(0,4):at==='down'?()=>eye(0,-3):guest&&at===kindOf(guest).called(guest)?(g=>()=>kindOf(g).where(g))(guest):spots.has(at)?(p=>()=>[p.x,p.y+.3,0])(spots.get(at)):null;
// The way up or down to a floor: one jump at a time, each within its reach.
const UP=6.2;
function route(to){const from=on()||b.floors[0];if(from===to)return[];const prev=new Map([[from,null]]),q=[from];
  while(q.length){const f=q.shift();if(f===to)break;for(const g of b.floors)if(!prev.has(g)&&Math.abs(g.y-f.y)<UP&&g.a<f.b+3&&g.b>f.a-3){prev.set(g,f);q.push(g)}}
  if(!prev.has(to))return null;const l=[];for(let f=to;f;f=prev.get(f))l.unshift(f);return l.slice(1)}
// Windows move and the floors are made again: a place is found by its window, each time.
const gap=(f,x)=>x<f.a?f.a-x:x>f.b?x-f.b:0;
const floorOf=p=>b.floors.filter(f=>f.id===p.id&&Math.abs(f.y-p.y)<.3).sort((f,g)=>gap(f,p.x)-gap(g,p.x))[0];
// One jump to the next floor: from the end nearest to it, never further than it can leap.
function*hop(f,v){const c=on()||b.floors[0],lo=c.a+.9,hi=c.b-.9,m=Math.min(1.6,(f.b-f.a)/2-.1),ta=f.a+m,tb=f.b-m;let land,off,over=.6; // it lands well inside: a body hangs over an end
  if(f.y<c.y-.3&&ta<=c.b+.6&&tb>=c.a-.6){ // down to a floor under this one: straight down it would land where it stands, so out over the nearer end, low and long, its hind paws clear of it
    const d=1.6+(c.y-f.y)*.3,ends=[[c.a-d,c.a+.6],[c.b+d,c.b-.6]].filter(([x])=>x>=f.a+.6&&x<=f.b-.6).sort((p,q)=>Math.abs(p[1]-b.at.x)-Math.abs(q[1]-b.at.x));if(!ends.length)return false;[land,off]=ends[0];over=.35} // from the very edge, its front paws on it
  else if(ta<=hi&&tb>=lo){land=clamp(b.at.x,Math.max(ta,lo),Math.min(tb,hi));off=clamp(land+(b.at.x<land?-1.2:1.2),lo,hi)} // above it: up through it, as through any floor
  else if(tb<lo){land=tb;off=lo}else{land=ta;off=hi}
  if(f.y>b.at.y&&!f.step&&!(ta<=hi&&tb>=lo))land+=land>b.at.x?.8:-.8; // a leap up falls short: aim further in
  if(Math.abs(off-b.at.x)>.3)yield*go(off,v);
  if(Math.abs(land-b.at.x)>4.5)return false;
  if(f.y<c.y-.3){const e=land<b.at.x?b.at.x-c.a:c.b-b.at.x,D=Math.abs(land-b.at.x),h=c.y-f.y;for(const o of[.35,.5,.7,.9,1.2]){over=o;if(D*2*Math.sqrt(o)/(Math.sqrt(o)+Math.sqrt(o+h))>e+.8)break}} // stopped short of the edge: a little higher, so as to be past it before it comes down to its height again
  aim=[land,f.y+.3,0];side(land>b.at.x);yield*wait(.5);yield*jump(land,f.y,over,true);
  const t=now+2;while(b.mode!=='ground'&&now<t)yield; // down on its paws first
  const at=on();return!!at&&at.id===f.id&&Math.abs(at.y-f.y)<.2}
function*reach(p,how){ // to a place: along the floor it is on, or from floor to floor
  const f0=floorOf(p);if(!roam||!f0)return;const v=CALM?Math.min(GAIT[how]||2.2,2.2):GAIT[how]||2.2,way=route(f0);if(!way)return;
  for(const f of way){if(!(yield*hop(f,v)))return; // it could not, or missed: the plan goes on from where it is
    felt(f.step?'stairs':'climb');note(`you jumped ${named(f)}`)}
  if(Math.abs(p.x-b.at.x)>.3)yield*go(p.x,v,how==='creep'?'low':'stand')}
function*will(moves){tone=null;
  for(const m of moves){const s=clamp(+m.secs||some(2,5),.8,20),g=target(m.at);
    if(m.do==='go'||m.do==='jump'){const p=spots.get(m.at);if(p){yield*reach(p,m.do==='jump'?'trot':m.how);if(p.into&&guest?.kind==='box'&&guest.landed&&!guest.leaving&&!inBox()&&Math.abs(b.at.x-guest.x)<2.5)yield*into(guest)}else if(m.do==='jump'&&roam&&!CALM)yield*jump(b.at.x,b.at.y,.7)}
    else if(m.do==='look'){if(!g){yield*watch(s);continue} // nowhere in particular: it looks around
      if(m.at==='you')you();const t=now+s;while(now<t){aim=g();yield}aim=null}
    else if(m.do==='pose'){const p=POSE[m.how]||'sit';if(p==='side')yield*flop(s);else{hold(p,p==='curl'?{lid:.3}:{});if(p==='sit'||p==='loaf')yield*watch(s);else yield*wait(s)}}
    else if(m.do==='paw'&&g){side(g()[0]>b.at.x,.6);yield*bat(g,3)}
    else if(m.do==='pounce'&&g&&roam)yield*stalk(g);
    else if(m.do==='mood'){tone=MOOD[m.how]||null;if(tone){if(tone.ear)to.ear=tone.ear;if(tone.pupil!=null)to.pupil=tone.pupil;if(tone.lid!=null)to.lid=tone.lid;if(tone.smile!=null)to.smile=tone.smile;if(tone.tail!=null)w.tail=tone.tail}yield*wait(.4)}
    else if(m.do==='skill'){const n=SKILL[m.how];if(n&&(roam||!ROAMING.has(n))){name=n;yield*(n==='yawn'?yawn():DEEDS[n](...(n==='nap'?[some(20,45)]:n==='type'?[some(8,14)]:[])));name='will'}}
    else if(m.do==='wait')yield*wait(s)}
  tone=null;yield*sit(2)}
DEEDS.will=will;
// A thing happened: it may think again soon, but not at once.
function stir(){due=Math.min(due,Math.max(45,now-thoughtAt+some(2,6)))}
function wish(){
  if(!mayThink||!placed||b.pin||game||away()||host.talking()||(asking&&now-asking<90)||now-thoughtAt<due)return;
  asking=thoughtAt=now;due=some(150,300)*(1.3-T('curious')*.6);spots=places();
  host.think?.({soul:Soul.words(soul),around:sense(true),places:[...spots.keys()]})}
function decided(v){asking=0;if(!v||!Array.isArray(v.moves)||!v.moves.length)return;
  if(v.thought){Soul.thought(soul,v.thought);note(`you thought: "${v.thought}"`);host.keep?.()}
  if(b.pin||game||away()||host.talking()||asleep)return;
  if(QUICK.has(name)||b.mode!=='ground')then=['will',v.moves];else start('will',v.moves)}
const QUICK=new Set(['ask','nag','fret','ready','thanks','joy','hello','huff','dizzy','puzzled','stopped','purr']);
const BOXED=new Set(['sit','loaf','nap','wash','scratch','yawn','purr','ask','thanks','puzzled','hello','notice','look','box','heed','stopped','bat','huff','dizzy','sniff','stretch','roll','flop','out','dance']);
function start(n,...a){if(!DEEDS[n])return;if(inBox()&&!BOXED.has(n)){then=[n,...a];n='out';a=[]}if(n==='bat'||n==='hunt')felt('play');asleep=false;if(laptop&&n!=='type')laptop.until??=now+.3;if(name==='play'&&ball)ball.until=now+1;name=n;deed=DEEDS[n](...a);aim=null;w.reach=[null,null,null,null];w.tilt=w.nod=0;b.hurry=false;to.mouth=to.puff=0;wake()}

/* What to do next: what it needs most, with some chance in it. */
function welcome(){note('they came back to the computer');felt('back');asleep=false;start(bond()>.5?'joy':'hello');host.back?.()}
let last='';
function next(){
  if(game)return start(game.phase==='come'?'come':game.phase==='ready'?'anew':'sit'); // a game goes on: between runs it sits and waits
  if(flight?.shut&&on()?.step&&!b.pin)return start('descend');
  wish();
  if(CALM||mouse.near||host.talking()||away()){last='';return start(away()?(feel.rest>.15?'nap':'loaf'):CALM?'loaf':'sit')}
  if(work&&last!=='type'&&Math.random()<.75){last='type';return start('type')}
  // While the person types it stays out of the way; late at night and on battery it is calm.
  const calm=typing()||low;if(typing()&&last!=='type'&&Math.random()<.5){last='type';return start('type')}
  const lz=.6+T('lazy')*.8,pl=.5+T('play'),bd=.4+T('bold')*1.2,cu=.5+T('curious');
  const l=[['sit',.25],['loaf',feel.rest*.8*lz],['nap',work?0:feel.rest>.5?feel.rest*lz:0],['wash',feel.groom],['scratch',feel.groom*.4],['stretch',.15+feel.rest*.2],['roll',feel.love*.3*(.5+bond())],['chase',feel.play*.35*pl],['sniff',feel.look*.2*cu]];
  if(roam&&!calm)l.push(['walk',.25+feel.look*.6*cu],['climb',b.floors.length>1?feel.look*.8*bd:0],['play',feel.play*.8*pl],['zoom',feel.play>.7?feel.play*.6*pl:0],['leap',feel.play*.2*bd]);
  // What came onto the screen draws it as much as it draws who it is, less each time it went to it.
  if(roam&&!calm&&guest&&!guest.leaving){const kd=kindOf(guest),v=kd.pull(guest);if(v>0)l.push([kd.deed,v])}
  if(inBox())l.push(['box',1.4]); // in a box, it may as well stay
  // Up on a step: nothing that runs, spins or rolls off it, and down again sooner or later.
  if(on()?.step){for(const q of l)if(['play','zoom','chase','leap'].includes(q[0]))q[1]=0;l.push(['down',.25+(1-T('bold'))*.4+feel.rest*.2])}
  const c=l.filter(([n])=>n!==last).map(([n,v])=>[n,v*v]);let r=Math.random()*c.reduce((a,q)=>a+q[1],0);for(const[n,v]of c)if((r-=v)<=0){last=n;return start(n)}
  start(last='sit')}

/* The mouse: it watches it, plays with it when it is teased, and enjoys a hand. */
const pointer=()=>[X(mouse.x)+cam,Y(mouse.y),.3],touchAt=()=>[X(mouse.x)+cam,Y(mouse.y),.4]; // in a game the world has gone by under the screen
const nearest=()=>{const g=touchAt();let m=9,i=0;for(let k=0;k<b.N;k++){const d=hyp(b.x[k*3]-g[0],b.x[k*3+1]-g[1]);if(d<m){m=d;i=k}}return[i,m]};

/* The face. */
function feature(dt){
  const k=1-Math.exp(-dt*14),m=mouse,seen=now-m.at<6;
  for(let i=0;i<2;i++){face.ears[i][0]+=(to.ear[0]-face.ears[i][0])*k*.7;face.ears[i][1]+=(to.ear[1]-face.ears[i][1])*k*.7}
  face.pupil+=(clamp(to.pupil+(m.play>.4?.3:0),0,1)-face.pupil)*k*.5;face.smile+=(to.smile-face.smile)*k;face.puff+=(to.puff-face.puff)*k;face.mouth+=(to.mouth-face.mouth)*Math.min(1,k*1.6);if(cry){const u=(now-cry.t)/cry.s;if(u<1)face.mouth=Math.max(face.mouth,cry.wide*Math.sin(clamp(u*1.1,0,1)*PI)**.7);else cry=null}
  let lid=to.lid;if(now>blink){if(now>blink+.16)blink=now+some(1.6,5);lid*=.02}if(slow>0){slow-=dt*.75;lid*=1-Math.sin(clamp(1-slow,0,1)*PI)**.6}
  for(let i=0;i<2;i++)face.lids[i]+=(lid-face.lids[i])*Math.min(1,dt*32);
  // Eyes go first, the head follows.
  let gx=0,gy=0;const g=aim||(seen&&!asleep?[X(m.x)+cam,Y(m.y),2.2]:null);if(g&&!aim&&deed&&!CALM&&hyp(g[0]-b.x[12],g[1]-b.x[13])<7&&b.speed<.5&&!['type','wash','scratch','huff'].includes(name))watchIt=g;else watchIt=null;
  if(g){const dx=g[0]-b.x[12],dy=g[1]-b.x[13],dz=g[2]-b.x[14],a=Math.atan2(dz,dx)-b.gazeYaw;gx=clamp(Math.atan2(Math.sin(a),Math.cos(a))*1.2,-1,1);gy=clamp((Math.atan2(dy,hyp(dx,dz))-b.gazePitch)*1.4,-1,1)}
  face.look[0]+=(gx-face.look[0])*Math.min(1,dt*24);face.look[1]+=(gy-face.look[1])*Math.min(1,dt*24);
  // The cap sits loose: it lags behind jumps and slips a little.
  const acc=[b.vyHead-(hat.v??0),0];hat.v=b.vyHead;hatV[0]+=(-acc[0]*.16-hat[0]*700*dt)-hatV[0]*20*dt;hat[0]=clamp(hat[0]+hatV[0]*dt,0,.28);if(hat[0]===0)hatV[0]=Math.max(0,hatV[0]);
  for(const i of[1,2]){hatV[i]+=-hat[i]*260*dt-hatV[i]*12*dt;hat[i]=clamp(hat[i]+hatV[i]*dt,-.35,.35)}}

/* Things: a ball of yarn and a laptop. */
thing('yarn',(m,c)=>{m.ball(1,c(0x8b7cf6,.12));for(let k=0;k<9;k++){const p=[];const ax=[Math.cos(k*2.4),Math.sin(k*1.7),Math.cos(k*.9+1)],l=hyp(...ax),n=ax.map(v=>v/l),u=[-n[1],n[0],0].map((v,i,a)=>v/(hyp(...a)||1)),q=[n[1]*u[2]-n[2]*u[1],n[2]*u[0]-n[0]*u[2],n[0]*u[1]-n[1]*u[0]],o=(k%3-1)*.35,r=Math.sqrt(1-o*o)*1.03;for(let i=0;i<=26;i++){const t=i/26*2*PI;p.push([0,1,2].map(j=>n[j]*o+(u[j]*Math.cos(t)+q[j]*Math.sin(t))*r))}
  p.forEach((a,i)=>{if(i){const b0=p[i-1],mid=a.map((v,j)=>(v+b0[j])/2);m.strip([b0,a],.06,c(k%2?0xa99cff:0x6f5fe0,.1),mid)}})}});
thing('laptop',(m,c)=>{const g=c(0xd5d8df,.5),d=c(0x23252e,.2);m.box([-.34,0,-.46],[.30,.035,.46],g);m.box([-.26,.035,-.40],[.10,.042,.40],d);
  const tilt=.35,ct=Math.cos(tilt),st=Math.sin(tilt),r=(x,y,z)=>[.30+x*ct+y*st,.03-x*st+y*ct,z];const quad=(a,e,n,k)=>{const v=[[0,0],[1,0],[1,1],[0,1]].map(([i,j])=>m.v(r(a[0],mix(a[1],e[1],j),mix(a[2],e[2],i)),n,k));m.tri(v[0],v[1],v[2]);m.tri(v[0],v[2],v[3])};
  quad([.02,0,-.46],[.02,.60,.46],[ct,-st,0],g);quad([0,0,-.46],[0,.60,.46],[-ct,st,0],d);quad([-.004,.04,-.42],[-.004,.56,.42],[-ct,st,0],c(0x4b57c9,2));
  for(let i=0;i<5;i++)quad([-.008,.46-i*.08,-.36],[-.008,.49-i*.08,-.36+.18+.3*((i*7%5)/5)],[-ct,st,0],c([0xcfd6ff,0x9ff0c8,0xffd59a][i%3],2))});
/* Zoomies' things, made of the same light as the rest: a cucumber, a cardboard
   box and a pile of two, a robot vacuum with its brush, a bird and its wings, and
   a fish to catch. */
thing('cucumber',(m,c)=>{m.turn([[0,-.4],[.06,-.39],[.1,-.355],[.122,-.3],[.134,-.2],[.136,0],[.132,.2],[.12,.3],[.098,.36],[.058,.393],[0,.402]],c(0x3d7a35,.35));
  for(let k=0;k<18;k++){const a=k*2.4,y=-.3+k*.034;m.ball(.016,c(0x86b860,.2),[.134*Math.cos(a),y,.134*Math.sin(a)])}m.turn([[.024,.395],[.02,.44],[0,.446]],c(0x7a6236,.1))});
thing('box',(m,c)=>{m.box([-.55,0,-.4],[.55,.88,.4],c(0xc59a69,.06)).box([-.56,.862,-.06],[.56,.886,.06],c(0xe2c99b,.3))});
thing('tower',(m,c)=>{const t=c(0xe2c99b,.3);m.box([-.55,0,-.4],[.55,.88,.4],c(0xc59a69,.06)).box([-.56,.862,-.06],[.56,.886,.06],t).box([-.49,.88,-.36],[.51,1.76,.38],c(0xb98f60,.06)).box([-.5,1.742,-.06],[.52,1.766,.06],t)});
thing('vacuum',(m,c)=>{m.turn([[0,.03],[.56,.03],[.6,.06],[.62,.14],[.62,.24],[.6,.31],[.55,.345],[0,.355]],c(0x2a2c33,.55),[0,0,0],40).turn([[.626,.1],[.633,.17],[.626,.24]],c(0x565a63,.25),[0,0,0],40);
  m.turn([[.2,.35],[.2,.362],[0,.362]],c(0x3a3d46,.6),[0,0,0],32).ball(.05,c(0x7fd3ff,2),[-.32,.356,0],[1,.3,1])});
thing('brush',(m,c)=>{for(let k=0;k<3;k++){const a=k*2.094;m.strip([[0,0,0],[Math.cos(a)*.16,-.01,Math.sin(a)*.16]],.008,c(0x9aa0aa,.1),[0,1,0])}});
thing('bird',(m,c)=>{const g=c(0x5f7397,.25);m.ball(.15,g,[0,.2,0],[1.3,.95,.95]).ball(.11,c(0xe9e3d6,.15),[-.06,.15,0],[1.1,.8,.8]).ball(.105,g,[-.19,.3,0]).ball(.07,g,[.22,.24,0],[1.3,.35,.9]);
  m.turn([[.035,0],[0,.075]],c(0xf2a33a,.3),[0,0,0],12,1,q=>[-.28-q[1],.3+q[0],q[2]]);for(const z of[-1,1])m.ball(.02,c(0x15131a,.8),[-.24,.33,z*.075])});
thing('wing',(m,c)=>{m.ball(.16,c(0x4d5f82,.2),[0,0,.13],[1,.14,.85])});
thing('fish',(m,c)=>{const g=c(0xf0a640,.7);m.ball(.13,g,[0,0,0],[1.35,.8,.42]);
  for(const z of[-1,1]){const n=[0,0,z];m.tri(m.v([.15,0,z*.012],n,g),m.v([.29,.11,z*.012],n,g),m.v([.29,-.11,z*.012],n,g));m.ball(.022,c(0x2a1d14,.8),[-.11,.03,z*.045])}});
function game3d(){for(const o of game.things){const k=o.until?clamp((o.until-now)*4,0,1):1;if(k<=0)continue;
  const y=o.y+o.bob,put=(n,f,u,s,p)=>things.push({name:n,f,u,s,o:p}),I=[k,0,0],J=[0,k,0],Z=[0,0,k];
  if(o.kind==='cucumber'){const a=(o.n*37%11/11-.5)*.5,c=Math.cos(a)*k,s=Math.sin(a)*k;put('cucumber',[0,-k,0],[c,0,-s],[s,0,c],[o.x,y+.135*k,0])} // lying down, a little askew
  else if(o.kind==='vacuum'){put('vacuum',I,J,Z,[o.x,y,0]);const a=o.ph*20,c=Math.cos(a)*k,s=Math.sin(a)*k;put('brush',[c,0,s],J,[-s,0,c],[o.x-.44,y+.035,.36])}
  else if(o.kind==='bird'){put('bird',I,J,Z,[o.x,y,0]);const t=.9*Math.sin(o.ph*16)-.2,c=Math.cos(t)*k,s=Math.sin(t)*k;put('wing',I,[0,c,s],[0,-s,c],[o.x+.02,y+.27,.02]);put('wing',I,[0,c,-s],[0,-s,-c],[o.x+.02,y+.27,-.02])}
  else if(o.treat){const a=o.ph*2.4,c=Math.cos(a)*k,s=Math.sin(a)*k,e=o.got?1-k:0; // turning; caught, it goes into its mouth
    put('fish',[c,0,s],J,[-s,0,c],[mix(o.x,b.x[12],e),mix(y+o.h/2,b.x[13]-.1,e),mix(0,b.x[14],e)])}
  else put(o.kind,I,J,Z,[o.x,y,0])}}
function props(dt){things=[];if(game?.things)game3d();if(guest)kindOf(guest).parts(guest,(n,f,u,s,o,solid)=>{if(solid)things.push({name:n,f,u,s,o})});
  if(ball){ball.vy-=39*dt;ball.x+=ball.vx*dt;ball.y+=ball.vy*dt;ball.a-=ball.vx*dt/.2;const g=b.ground(ball.x,ball.y)+.2;if(ball.y<g){ball.y=g;ball.vy=ball.vy<-2?-ball.vy*.5:0;ball.vx*=1-dt*1.4}
    if(ball.x<b.walls[0]+.2||ball.x>b.walls[1]-.2){ball.x=clamp(ball.x,b.walls[0]+.2,b.walls[1]-.2);ball.vx*=-.6}
    const k=clamp((ball.until-now)*4,0,1)*.2;if(k<=0)ball=null;else{const c=Math.cos(ball.a)*k,s=Math.sin(ball.a)*k;things.push({name:'yarn',f:[c,s,0],u:[-s,c,0],s:[0,0,k],o:[ball.x,ball.y,.1]})}}
  if(laptop){laptop.k=Math.min(1,laptop.k+dt*5);const k=laptop.until?clamp((laptop.until-now)*4,0,1):laptop.k;if(laptop.until&&k<=0)laptop=null;else{const c=Math.cos(laptop.yaw)*k,s=Math.sin(laptop.yaw)*k;things.push({name:'laptop',f:[c,0,s],u:[0,k,0],s:[-s,0,c],o:[laptop.x,laptop.y,laptop.z]})}}}

/* A kitten for every session, at most five, each with a body of its own. A green
   collar plays, an orange one sits and waves because it waits for the person, and
   a red one has stopped and sleeps. They keep close to the big one. */
const K=.46,COLLAR={works:[.10,.62,.26],asks:[1,.42,.03],stopped:[.85,.10,.09]};
let kits=[],flank=1;
const beside=i=>b.at.x+flank*(1.4+i*.76);
function crew(l){l=l.slice(0,5);kits.length=Math.min(kits.length,l.length);
  l.forEach((s,i)=>{let c=kits[i];if(!c){const q=Body();c=kits[i]={b:q,n:i*1.7,ears:[[.3,0],[.3,0]],lids:[1,1],look:[0,0],due:0,blink:0,new:true}}c.state=s});wake()}
function kitten(c,i,dt){const q=c.b,u=q.want,here=on(),f=here||{a:b.at.x-9,b:b.at.x+9,y:b.at.y};
  q.floors=b.floors.map(g=>({a:g.a/K,b:g.b/K,y:g.y/K}));q.walls=b.walls&&b.walls.map(v=>v/K);
  const tx=clamp(beside(i),f.a+.5,f.b-.5),x=q.at.x*K,y=q.at.y*K,lost=Math.abs(tx-x)>9||Math.abs(b.at.y-y)>7;
  if(c.new||lost&&b.mode==='ground'){if(b.mode!=='ground')return;c.new=false;u.posture='sit';q.put(tx/K,b.at.y/K,flank>0?PI-1:1)}
  const d=tx-x,home=b.mode==='ground'&&!b.pin,far=c.run?Math.abs(d)>.12:Math.abs(d)>.55;
  if(q.mode==='ground'&&!q.flying()){
    if(home&&Math.abs(b.at.y-y)>.15){ // after it, up or down
      if(now>c.due){c.due=now+1.2+i*.2;u.posture='coil';c.jump=now+.35}
      if(c.jump&&now>c.jump){c.jump=0;u.posture='fly';q.hurry=true;q.leap(tx/K,b.at.y/K,.8)}}
    else if(home&&far){c.run=true;u.posture='stand';u.tail=1.3;u.yaw=d>0?.15:PI-.15;u.speed=clamp(Math.abs(d)/K*1.6,1.2,6);u.reach=[null,null,null,null];u.gaze=null}
    else{c.run=false;u.speed=0;u.tail=null;q.hurry=false;const r=Math.cos(q.yaw)>=0;u.flip=r?1:-1;
      if(now>c.due){c.due=now+some(3,8);c.act=Math.random();u.yaw=c.state==='works'&&c.act<.35?(b.at.x>x?.5:PI-.5):r?1.1:PI-1.1}
      const m=q.x,wave=(a,e,s)=>{const cs=Math.cos(q.gazeYaw),sn=Math.sin(q.gazeYaw),z=r?1:-1;return[m[12]+a*cs-s*z*sn,m[13]+e,m[14]+a*sn+s*z*cs]},paw=r?1:0;u.reach=[null,null,null,null];u.tilt=0;
      if(c.state==='stopped'){u.posture='curl';u.gaze=null}
      else if(c.state==='asks'){u.posture='sit';u.gaze=[m[12],m[13]+.8,m[14]+9];if((now+c.n)%4<2.4)u.reach[paw]=wave(.30,.10+.10*Math.sin(now*9+c.n),.42)}
      else if(c.act<.35){u.posture='sit';u.gaze=[b.x[12]/K,b.x[13]/K,0];u.reach[(now*2.2|0)%2]=wave(.35+.2*Math.sin(now*13),.0,.15)} // boxes at the big one
      else if(c.act<.55){u.posture='side';u.gaze=null}
      else if(c.act<.75){u.posture='sit';u.gaze=null;u.reach[paw]=wave(.40,-.2+.03*Math.sin(now*13),.10);u.nod=.05*Math.sin(now*13)}
      else{u.posture='sit';u.gaze=now-mouse.at<6?[X(mouse.x)/K,Y(mouse.y)/K,6]:null}}}
  else if(q.vy<-3)u.posture='fall';
  const n=Math.max(1,Math.ceil(dt/.034));for(let k=0;k<n;k++)q.step(dt/n);
  if(now>c.blink+.15)c.blink=now+some(1.5,5);const lid=c.state==='stopped'&&!c.run?0:now>c.blink?.02:1;for(let k=0;k<2;k++)c.lids[k]+=(lid-c.lids[k])*Math.min(1,dt*26)}
const litter=()=>game?.stage?[]:kits.filter(c=>!c.new).map(c=>{const p=c.b.com();return{body:c.b,k:K,x:0,y:0,v:{ground:b.ground(p[0]*K,p[1]*K),ears:c.ears,look:c.look,pupil:.75,lids:c.lids,mouth:0,layers:9,collar:COLLAR[c.state]}}});

/* Where it is on the screen: the point between its paws. */
let base=null;
const spot=()=>{const c=b.com(),g=b.mode==='ground'?b.at.y:c[1]-.78;base=base==null||Math.abs(base-g)>3?g:mix(base,g,b.mode==='ground'?.25:1);return[(c[0]-cam)*S,-base*S]};

let timer=0,raf=0,lastT=0;
const wake=()=>{clearTimeout(timer);cancelAnimationFrame(raf);raf=requestAnimationFrame(frame)};
/* As often as there is something to see: 60 a second in motion, 30 at rest, 12
   asleep, and two when nobody is here. */
let every=0;
function again(){const lively=b.pin||b.mode!=='ground'||b.speed>.3||b.motion>.2||ball||mouse.near||name==='purr'||name==='type'||game?.phase==='run'||game?.phase==='over'||kits.some(c=>c.run||c.b.mode!=='ground')||!!guest&&kindOf(guest).lively(guest);
  const tells=QUICK.has(name)||!!cry; // what it has to say is seen properly, even from across the room
  every=game?.phase==='pause'?.25:lively?0:!tells&&(CALM||away())?.45:asleep?1/15:1/30;
  if(every>.2)timer=setTimeout(()=>{raf=requestAnimationFrame(frame)},every*1000);else raf=requestAnimationFrame(frame)}
/* Whatever goes wrong in one frame, the next one comes: an animal that stops
   for good leaves only its badge, hanging where its head was. What went wrong is
   told once, and a body that came apart is stood up again where it last was. */
let said=new Set,good=null;
function trouble(m){if(said.size<20&&!said.has(m)){said.add(m);host.fault?.(m)}}
function frame(){
  const t=clock();let dt=t-lastT;if(dt<Math.max(.004,every-.006)){raf=requestAnimationFrame(frame);return}lastT=t;if(!placed)return;dt=Math.min(dt,.6);now=t;
  try{live(dt)}catch(e){trouble(String(e?.message||e)+' '+(e?.stack||'').slice(0,400))}
  if(!b.x.every(Number.isFinite)){trouble('the body came apart while '+name);name='';deed=null;b.put(...(good||[0,0]),Number.isFinite(b.yaw)?b.yaw:.95);fr=null;base=null;wake()}
  else if(b.mode==='ground')good=[b.at.x,b.at.y];
  again()}
function live(dt){
  if(game?.phase==='pause'){if(now-game.paused>90)quit();else{render();return}} // paused: all of it stands still; left too long, the game ends
  think(dt);const n=Math.max(1,Math.ceil(Math.min(dt,.12)/.034));for(let i=0;i<n;i++)b.step(Math.min(dt,.12)/n);b.vyHead=b.x[13]-(b.lastHead??b.x[13]);b.vyHead/=Math.max(dt,.001);b.lastHead=b.x[13];
  feature(dt);props(Math.min(dt,.05));if(b.mode==='ground'&&!b.pin){const mid=(b.walls[0]+b.walls[1])/2,away=b.at.x-mid;if(away*flank>3.2)flank=-flank}
  if(!game?.stage)kits.forEach((c,i)=>kitten(c,i,Math.min(dt,.12))); // the kittens wait out a game
  host.moved(spot(),{up:b.mode!=='ground',speed:b.speed,cam:cam*S});render()} // placed first, then drawn there
function think(dt){need(dt);guestTick(dt);
  const m=mouse;m.play=Math.max(0,m.play-dt*.5);const d=hyp(X(m.x)-b.x[6]+cam,Y(m.y)-b.x[7]);m.near=d<1.7&&now-m.at<4&&!game;m.d=d;
  if(b.pin){w.posture='hang';w.speed=0;aim=person();if(purring){purring=false;host.purr?.(false)}return}
  if(game?.phase==='run'){race(dt);w.gaze=aim;return} // in a run the game moves it, not its deeds
  if(b.mode==='air'&&!['leap','climb','joy','ready','hunt','play','will','heed','stairs','descend','down','box','out','flutter','toy','bird','come','anew','ouch'].includes(name)&&name!=='fall'){name='fall';deed=fall()}
  // Teased with the mouse, it can't help itself.
  if(m.play>.75&&!game&&!CALM&&!asleep&&!host.talking()&&!QUICK.has(name)&&name!=='bat'&&name!=='hunt'&&b.mode==='ground'){m.play=.2;if(d<1.6)start('bat');else if(d<5&&roam&&Y(m.y)<b.at.y+2&&!on()?.step)start('hunt')}
  if(m.near&&b.speed>.5&&!['bat','hunt','fall','zoom','climb','leap','joy','ready','nag','fret','will','stairs','descend','down','box','out','flutter','toy','bird','bask'].includes(name))start('sit',4);
  if(!deed||deed.next().done){deed=null;if(then){const n=then;then=null;start(...n)}else next()}
  const pr=name==='purr'&&now<calmTo;if(pr!==purring){purring=pr;host.purr?.(pr,pan())}
  w.gaze=aim||watchIt}
/* The edge it stands on is a line, and the camera looks down on it a little: what
   stands further forward draws lower. The edge is put at the front of what is on it,
   its paws or a laptop before it, so nothing hangs over the edge, or below the screen. */
let fr=null;
function edgeZ(){let z=b.at.z+.14;if(guest?.kind==='box'&&b.at.z<-.05)z=Math.max(z,.14);/* in a box behind the line it walks along, the edge stays where it was */if(laptop&&!(laptop.until<now))z=Math.max(z,laptop.z+.34*Math.abs(Math.sin(laptop.yaw))+.46*Math.abs(Math.cos(laptop.yaw)));if(ball)z=Math.max(z,.1+.22);/* the yarn rolls at depth .1 */
  fr=fr==null||!Number.isFinite(fr)||b.mode!=='ground'?z:fr+(z-fr)*.06;return fr}
function render(){
  // In a game the picture is the stage: its ground stays where it is, and the world goes by.
  const c=b.com(),o=host.origin(),st=game?.stage,lift=(st?.3:edgeZ())*Math.sin(.20),oy=Y(o[1])-lift; // o: the world point in the middle of the canvas, in points. The camera looks down a little: the line it stands on, at its own depth, is put exactly on the edge
  loose+=((b.pin?.25:b.limp>0?1:0)-loose)*.2;
  if(!lost)fur.draw(b,{x:X(o[0])+cam,y:oy,sunny:sunOn(),shades:st&&shades(),floor:st&&game.y0,scale:S*(devicePixelRatio||1),ground:b.ground(c[0],c[1]),ears:face.ears,look:face.look,pupil:face.pupil,lids:face.lids,smile:face.smile,mouth:face.mouth,puff:face.puff,loose,cap:host.cap?.(),capAt:hat,things,kits:litter(),layers:16,wind:[clamp(-(b.vx??0)*.03-Math.cos(b.yaw)*b.speed*.05,-.8,.8),clamp(-(b.vy||0)*.02*(b.mode==='air'),-.6,.6),0]});
  paint(lift)}

/* The world's picture: wherever what is out is, a little larger, in whole points.
   It goes along with it, is made larger only when it needs more room, and is drawn
   again only when something in it changed. In a game it is the stage, with the
   land behind it. */
let sceneR=null,sceneKey='';
function paint(lift){
  const st=game?.stage,v=!scene||sceneLost?null:st?backdrop(st):guest?kindOf(guest).paint(guest):null;
  if(!v){if(sceneR){sceneR=null;sceneKey='';host.sceneAt?.(null)}return}
  const d=devicePixelRatio||1;let r=sceneR;
  if(st)r=[st.x,st.y,st.w,st.h];
  else{const[x0,y0,x1,y1]=v.r,L=(x0-cam)*S,R=(x1-cam)*S,T0=-(y1+lift)*S,B0=-(y0+lift)*S;v.things=[];kindOf(guest).parts(guest,(n,f,u,s,o)=>v.things.push({name:n,f,u,s,o}));
    if(!r||L<r[0]||R>r[0]+r[2]||T0<r[1]||B0>r[1]+r[3]||(R-L)*(B0-T0)*5<r[2]*r[3]){const W=Math.ceil((R-L+40)/64)*64,H=Math.ceil((B0-T0+40)/64)*64;r=[Math.round((L+R-W)/2*d)/d,Math.round((T0+B0-H)/2*d)/d,W,H]}}
  if(!sceneR||r[2]!==sceneR[2]||r[3]!==sceneR[3])scene.size(Math.round(r[2]*d),Math.round(r[3]*d));
  if(!sceneR||r.some((q,i)=>q!==sceneR[i])){host.sceneAt?.(r,!!st);sceneKey=''}
  sceneR=r;const key=v.key?`${v.key}|${lift.toFixed(4)}`:'';if(key&&key===sceneKey)return;sceneKey=key;
  scene.draw({x:X(r[0]+r[2]/2)+cam,y:Y(r[1]+r[3]/2)-lift,scale:S*d,...v})}

b.onland=v=>{feel.play-=.02;hatV[0]+=v*.2;if(v>26&&name==='fall'){start('dizzy')}};
return{b,feel,face,mouse,
  size(s,wide,high){S=s;const d=devicePixelRatio||1;fur.size(Math.round(wide*d),Math.round(high*d));world()},
  screen(v){const moved=v.x!==scr.x||v.y!==scr.y||v.w!==scr.w||v.h!==scr.h;scr={...v};if(moved&&placed){clear();if(game)quit()}world()}, // what came out, and a stage, belong to the screen they came out on
  key(){const back=away()&&placed&&!game;keyAt=now;keys++;if(back)welcome();if(['sit','loaf','type'].includes(name))wake()},saving(v){low=v},sense,
  windows(l){const was=on();const top=l[0],fresh=known.size&&l.find(q=>!known.has(q.id));known=new Set(l.map(q=>q.id));
    if(top&&top.id!==front){const first=front==null;front=top.id;frontApp=top.app;if(!first&&!asleep&&!CALM&&b.mode==='ground'&&!b.pin&&!host.talking()&&now-stood>8&&['sit','loaf','wash','look','sniff'].includes(name)){stood=now;start('notice',fresh||top)}}
    if(was?.id&&!was.step&&!l.some(q=>q.id===was.id))note(`the ${was.app||''} window under you went away and you fell`);
   const old=was&&wins.find(q=>q.id===was.id),neu=old&&l.find(q=>q.id===old.id);wins=l;
    // It rides along when the window under it is moved.
    if(old&&neu&&b.mode==='ground'&&!b.pin&&was.id&&(old.x!==neu.x||old.y!==neu.y)){const dx=X(neu.x-old.x),dy=-X(neu.y-old.y);if(hyp(dx,dy)<6){b.at.x+=dx;b.at.y+=dy;for(let i=0;i<b.N;i++){b.x[i*3]+=dx;b.x[i*3+1]+=dy}b.feet.forEach(f=>{f.x+=dx;f.y+=dy})}}
    world();if(placed)wake()},
  put(px,py,r=false){world();hold('sit');b.put(X(px),Y(py),r?.95:PI-.95);placed=true;base=null;wake()},
  // Its soul from the app: the one it had, or none yet, and then it is born.
  soul(v){soul=v&&v.v===1&&v.traits?v:Soul.born();const{feel:f,line}=Soul.since(soul);Object.assign(feel,f);if(line)note(line);host.keep?.()},
  kept:()=>soul&&Soul.save(soul,feel),who:()=>Soul.words(soul),talked(text){felt('talk',text)},name:()=>soul?.name,
  thinks(v){mayThink=!!v},plan:decided,
  crew,roam(v){roam=v;if(!v){if(['walk','climb','play','zoom','leap','hunt','stairs','heed','flutter','toy','bird','bask'].includes(name))start('sit');bye()}},
  work(v){if(v&&!work&&!QUICK.has(name))then=['type'];work=v},
  cursor(x,y){const t=clock(),dt=Math.max(.01,t-mouse.at),v=hyp(x-mouse.x,y-mouse.y)/dt/S;const back=t-Math.max(mouse.at,keyAt)>AWAY&&!game;if(dt<.4&&mouse.d<4.5){const turn=Math.sign(x-mouse.x);if(v>7&&turn!==mouse.turn)mouse.play=Math.min(1,mouse.play+.22);mouse.turn=turn||mouse.turn}mouse.x=x;mouse.y=y;mouse.at=t;if(back&&placed)welcome()},
  do(n){before=name||before;if(asleep&&n!=='nap')asleep=false;if(b.pin||game)return;start(n)},can:n=>n in DEEDS,doing:()=>name,asleep:()=>asleep,
  stroke(){calmTo=now+1.1;felt('stroke');if(name!=='purr')note('they stroked you');if(asleep)return;if(name!=='purr'&&!b.pin&&b.mode==='ground')start('purr')},
  poke(){const[i]=nearest(),s=Math.sign(b.x[i*3]-X(mouse.x))||1;b.impulse(i,s*9,3,-5);to.ear=[1,-.3];note(i>=b.TAIL?'they pulled your tail':'they poked you');felt(i>=b.TAIL?'tail':'poke');if(asleep)start('stretch');else if(i>=b.TAIL){start('huff')}else if(name!=='type')start(Math.random()<.4?'hello':'sit',3);if(i<b.TAIL&&Math.random()<.5)say('trill')},
  grab(x,y){if(game)quit();deed=null;name='held';asleep=false;laptop&&(laptop.until=now+.2);ball&&(ball.until=now+.2);b.grab([X(x),Y(y),0]);hold('hang',{ear:[.8,-.2],pupil:.8,sway:.1});w.yaw=right()?1.1:PI-1.1;wake()},
  drag(x,y){if(b.pin){b.pin[0]=X(x);b.pin[1]=Y(y)}},
  drop(vx,vy,hard){if(hard||hyp(vx,vy)>500)felt(hard?'shaken':'thrown');note(hard?'they shook you until you were dizzy':hyp(vx,vy)>500?'they threw you through the air':'they picked you up and put you down');b.release(X(vx),Y(vy));name='fall';deed=fall();if(hard)then=['dizzy'];wake()},
  box(){let a=1e9,c=-1e9,d=1e9,e=-1e9;for(let i=0;i<b.N;i++){a=Math.min(a,b.x[i*3]-b.R[i]);c=Math.max(c,b.x[i*3]+b.R[i]);d=Math.min(d,b.x[i*3+1]-b.R[i]);e=Math.max(e,b.x[i*3+1]+b.R[i])}e+=.25;return[(a-cam)*S,-e*S,(c-a)*S,(e-d)*S]},
  over(x,y){mouse.x=x;mouse.y=y;return nearest()[1]<.34},
  head:()=>[(b.x[12]-cam)*S,-(b.x[13]+.62)*S],flank:()=>flank,
  // The kittens can be touched too: where each is, and a hop when it is.
  kits:()=>game?.stage?[]:kits.filter(c=>!c.new).map(c=>{const q=c.b;let a=1e9,z=-1e9,d=1e9,e=-1e9;for(let i=0;i<q.N;i++){if(i<q.TAIL){a=Math.min(a,q.x[i*3]-q.R[i]);z=Math.max(z,q.x[i*3]+q.R[i])}d=Math.min(d,q.x[i*3+1]-q.R[i]);e=Math.max(e,q.x[i*3+1]+q.R[i])}return[a*K*S,-(e+.3)*K*S,(z-a)*K*S,(e+.3-d)*K*S]}),
  tap(i){const c=kits.filter(q=>!q.new)[i];if(!c)return;if(c.b.mode==='ground'&&!CALM){c.b.want.posture='fly';c.b.hurry=true;c.b.leap(c.b.at.x,c.b.at.y,.45)}host.say?.('mew','',pan());wake()},
  last:()=>{const c=kits[kits.length-1];return c&&!c.new&&!game?.stage?[c.b.x[12]*K*S,-c.b.at.y*K*S]:null},spot,wake,frame,away,aloft:()=>b.mode==='ground'&&!!on()?.id&&!on().step,
  // Zoomies: open, then what the person presses.
  game(cmd,v){if(cmd==='open'){const ok=zoomies();wake();return ok}if(!game)return false;
    if(cmd==='jump')press(v!==false);else if(cmd==='duck')duck(!!v);else if(cmd==='pause')hush();else if(cmd==='resume')resume();else if(cmd==='again')retry();else if(cmd==='close')quit();
    wake();return true},
  playing:()=>score()||null}};
