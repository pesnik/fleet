/* What it does with its body (`body.js`), and what shows on its face.

   A deed is a small program that says what it wants: go there, hold yourself
   like this, look at that, put this paw there. The body works out how, so a deed
   can be broken off at any moment and the next one starts from wherever it is.
   What it feels like doing comes from a few needs that rise and fall (`feel`).

   Places are in the body's own units here; `S` is how many points one unit has. */
const Alive=host=>{
const clamp=(v,a,b)=>Math.max(a,Math.min(b,v)),mix=(a,b,t)=>a+(b-a)*t,some=(a,b)=>a+Math.random()*(b-a),pick=l=>l[Math.random()*l.length|0],hyp=Math.hypot,PI=Math.PI;
const CALM=matchMedia('(prefers-reduced-motion: reduce)').matches,AWAY=120;
const b=Body(),w=b.want,made=[],thing=(n,f)=>{made.push([n,f]);fur.thing(n,f)};let fur=Fur(host.canvas,host.kind),lost=false;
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
let steps=[],flight=null,game=null,cam=0; // stairs that came out; a game, and how far the world went by in it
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
const named=f=>f.step?'onto a step of the stairs':f.id?`onto the ${f.app||''} window`:'down to the bottom of the screen';

/* Senses: what it notices around it, and remembers for a while. The same things
   steer its body and are told to its brain, in words. */
let keyAt=-1e3,keys=0,front=null,known=new Set,frontApp='',low=false,diary=[],stood=0;
/* Its soul (`Soul`): who it is. Its temperament leans every choice it makes. */
let soul=null;const T=k=>soul?soul.traits[k]:.5,bond=()=>soul?soul.bond:.3;
const felt=(e,text)=>{stir();if(Soul.felt(soul,e,Date.now(),text))host.keep?.()};
const there=()=>Math.max(mouse.at,keyAt),away=()=>now-there()>AWAY; // a person typing with the mouse still is there all the same
const hour=()=>new Date().getHours(),night=()=>hour()>=23||hour()<6,typing=()=>now-keyAt<2.5;
const note=s=>{if(diary.length&&diary[diary.length-1].s===s)diary.pop();diary.push({t:now,s});if(diary.length>8)diary.shift()};
const where=()=>{const f=on();return f?.step?'on a step of the stairs':f?.id?`on top of the ${f.app||'a'} window`:'at the bottom of the screen'};
const ago=t=>{const m=Math.round((now-t)/60);return m<1?'just now':m<60?m+' min ago':Math.round(m/60)+' h ago'};
const DOING={sit:'sitting',walk:'walking',climb:'climbing onto a window',type:'typing at your little laptop',nap:'napping',loaf:'lying like a loaf of bread',wash:'washing',scratch:'scratching your ear',stretch:'stretching',play:'playing with a ball of yarn',zoom:'running around',roll:'lying on your side',flop:'lying on your side',purr:'purring',hunt:'stalking the mouse pointer',bat:'boxing at the mouse pointer',notice:'looking at something new',chase:'chasing your tail',sniff:'sniffing',will:'doing what you wanted to do',ask:'telling them that work waits for them',nag:'pawing at the screen, because work still waits for them',stopped:'sulking, because work stopped at a limit',fret:'worrying, because work runs on little',
  spy:'looking at the stairs that came out',stairs:'going up the stairs',descend:'coming down the stairs, because they fold away',down:'jumping down from the stairs',come:'coming to play Zoomies',anew:'waiting at the start of a game of Zoomies',zoomies:'running in a game of Zoomies',ouch:'getting up after running into something in Zoomies'};
function sense(self=false){
  const d=new Date(),at=(b.at.x-b.walls[0])/(b.walls[1]-b.walls[0]),up=Math.round((b.at.y-b.floors[0].y)*S),m=mouse,apps=[...new Set(wins.map(q=>q.app).filter(Boolean))].slice(0,8),most=Object.entries({'sleepy':feel.rest,'playful':feel.play,'curious':feel.look,'loved':feel.love}).sort((a,c)=>c[1]-a[1]).slice(0,2).map(e=>e[0]);
  return['Where you are and what is around you:',
    `- you are ${where()}, ${at<.33?'on the left':at>.67?'on the right':'in the middle'}${up>20?`, ${up} points above the bottom`:''}`,
    self?`- right now you are ${DOING[name]||'sitting'}; you feel ${most.join(' and ')}${typing()?'; they are typing':''}`:`- before they spoke to you, you were ${DOING[before]||'sitting'}; you feel ${most.join(' and ')}`,
    `- it is ${d.toLocaleDateString('en',{weekday:'long'})}, ${d.toTimeString().slice(0,5)}${night()?', late at night':''}${low?', and the computer saves its battery':''}`,
    frontApp&&`- they are using ${frontApp}`,apps.length>1&&`- open windows: ${apps.join(', ')}`,
    kits.length&&`- ${kits.length===1?'a kitten is':kits.length+' kittens are'} with you, one for each running session`,
    flight&&steps.some(s=>s.open)&&`- ${steps.filter(s=>s.open).length} steps came out on the screen ${ago(flight.at)}, like shelves you can jump up${flight.shut?'; they are folding away again':''}`,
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
function*jump(x,y,over=.55,soft=!!on()?.step){const d=x-b.at.x;if(Math.abs(d)>.3)side(d>0,.12);w.speed=0;
  const t0=now+1.2;while(Math.abs(Math.atan2(Math.sin(w.yaw-b.yaw),Math.cos(w.yaw-b.yaw)))>.25&&now<t0)yield;
  hold('coil',{ear:[.05,0],pupil:.95,sway:.3,beat:2});aim=[x,y+.4,0];w.quick=true;yield*wait(.42);b.hurry=true;w.posture='fly';b.leap(x,y,over);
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

/* Stairs. Now and then a few steps come out on the screen for a while, like
   shelves on a wall, and fold away again. What it does with them is its own: if
   it goes up, how far it dares, what it does on the way and how it comes down
   come from its temperament and how it feels, and with a brain it may also
   choose a step as a place to go. Every jump is its own physics. A step never
   folds under a paw, or while anyone is in the air. */
let stepN=0,lived=0,stairsDue=some(300,900);
const weigh=l=>{const c=l.filter(q=>q[1]>0);let r=Math.random()*c.reduce((a,q)=>a+q[1],0);for(const q of c)if((r-=q[1])<=0)return q[0];return c[0]?.[0]};
// A way up from where it stands: each step a jump from the one before, with room for its head under the next.
function layout(){
  const here=on()||b.floors[0],lo=X(scr.x)+.5,hi=X(scr.x+scr.w)-.5,ceil=Y(scr.y)-3.2,room=ceil-here.y;
  if(room<3.4)return null;
  for(let n=0;n<40;n++){
    const many=3+(Math.random()*4|0),rise=clamp(room/(many+.5),1.25,2.3),hill=many>3&&Math.random()<.3,keep=hill?1:pick([1,1,1,.7,.4,0]),l=[]; // a flight, a wander, a zigzag; or up and down again
    let d=b.at.x-lo<hi-b.at.x?1:-1,p={a:b.at.x,b:b.at.x},y=here.y;if(Math.random()<.25)d=-d;
    for(let i=0;i<many;i++){const up=!hill||i<Math.ceil(many/2),w=some(3,3.8)+(i===many-1&&!hill?.8:0),r=i?rise*some(.85,1.15):Math.max(2.3,rise)*some(1,1.12);let s=null;
      for(const e of!i||Math.random()<keep?[d,-d]:[-d,d]){const g=i?some(.3,1.1):some(.5,1.4),a=e>0?p.b+g:p.a-g-w,q={a,b:a+w,y:y+(up?1:-1)*r};
        // Never so low over a floor that a head under it, or a cat sitting up, would get caught on it.
        if(q.a<lo||q.b>hi||q.y>ceil||l.some(o=>o.a<q.b-.3&&o.b>q.a+.3&&Math.abs(o.y-q.y)<2.7)||b.floors.some(f=>!f.step&&f.a<q.b+.3&&f.b>q.a-.3&&q.y>f.y-.3&&q.y<f.y+2.2))continue;s=q;d=e;break}
      if(!s)break;l.push(s);p=s;y=s.y}
    if(l.length>=3)return l}
  return null}
// They come out one after another, from the one nearest to it. Asked for, they come whatever it is doing.
function raise(asked){
  if(flight||game||!placed||b.pin||b.mode!=='ground'||b.flying())return false;
  if(!asked&&(!roam||CALM||asleep||away()||host.talking()||typing()||low||QUICK.has(name)))return false;
  const l=layout();if(!l)return false;
  flight={at:now,until:now+some(110,230),shut:0,next:0,went:0};
  steps=l.map((s,i)=>({...s,id:'step'+(++stepN),out:now+.2+i*.17,seen:false,open:false,gone:0}));
  note('stairs came out on the screen, step after step');
  if(!asleep){if(QUICK.has(name))then=['spy'];else start('spy')}
  return true}
// Their time is up: they fold away, the furthest first. Up on one, it comes down.
function fold(){if(!flight||flight.shut)return;flight.shut=now;flight.next=now+.6;note('the stairs folded away again');
  if(on()?.step&&!asleep&&!b.pin&&name!=='descend'){if(QUICK.has(name))then=['descend'];else start('descend')}}
const paw=s=>[8,12,16,20].some(k=>b.x[k*3]>s.a-.3&&b.x[k*3]<s.b+.3&&Math.abs(b.x[k*3+1]-s.y)<.6);
const kitOn=s=>kits.some(c=>{const q=c.b;return!c.new&&Math.abs(q.at.y*K-s.y)<.25&&q.at.x*K>s.a-.5&&q.at.x*K<s.b+.5});
function stairsTick(dt){
  if(!away())lived+=dt;
  if(!flight){if(game)stairsDue=Math.max(stairsDue,lived+300);else if(lived>stairsDue){stairsDue=lived+some(20,40);raise(false)}return} // if it can't be now, soon; not just after a game
  let moved=false;
  for(const s of steps){if(!s.seen&&now>=s.out)s.seen=moved=true;if(s.seen&&!s.open&&!s.gone&&now>s.out+.35){s.open=true;world()}}
  if(!flight.shut&&now>flight.until&&(name!=='stairs'||now>flight.until+90))fold(); // not in the middle of a climb
  if(flight.shut&&now>flight.next){flight.next=now+.28;
    if(!(b.pin||b.flying()||b.mode!=='ground'||kits.some(c=>c.b.flying()||c.b.mode!=='ground'))){
      // Never the one it stands on, nor one a kitten stands on, nor the way down from where it is.
      const at=on()?.step||steps.find(s=>s.open&&paw(s)),l=steps.filter(s=>!s.gone&&s!==at&&!(s.open&&(paw(s)||kitOn(s)||at&&s.y<=at.y+.5)));
      if(l.length){const far=s=>Math.abs((s.a+s.b)/2-b.at.x)+Math.abs(s.y-b.at.y),s=l.sort((p,q)=>far(q)-far(p))[0];s.gone=now;s.open=false;moved=true;world()}}}
  const n=steps.length;steps=steps.filter(s=>!s.gone||now-s.gone<.6);if(steps.length<n)moved=true;
  if(moved)shown();
  if(flight.shut&&!steps.length){flight=null;stairsDue=lived+some(600,1800)}}
const shown=()=>host.steps?.(steps.filter(s=>s.seen).map(s=>({id:s.id,x:s.a*S,y:-s.y*S,w:(s.b-s.a)*S,out:!s.gone})));
// Gone at once: the screen changed under them.
function clear(){if(!flight)return;flight.shut=flight.shut||now;for(const s of steps)if(!s.gone){s.gone=now;s.open=false}world();shown()}
// Steps came out: it stops and looks at them, one after another, up to the last.
function*spy(){const l=steps.filter(s=>!s.gone);if(!l.length)return;const c=s=>[(s.a+s.b)/2,s.y+.2,0];
  hold(w.posture==='loaf'?'loaf':'sit',{ear:[.02,0],pupil:.95});w.quick=true;side(c(l[0])[0]>b.at.x,.6);aim=c(l[0]);yield*wait(some(.9,1.4));w.tilt=pick([-.35,.35]);yield*wait(.6);w.tilt=0;
  for(const s of l.slice(1)){aim=c(s);yield*wait(some(.35,.7))}aim=null;feel.look=Math.min(1,feel.look+.3);feel.play=Math.min(1,feel.play+.1)}
/* Up the stairs, and down again. How high it means to go, what it does on each
   step and how it comes down are its own, from who it is and how it feels. */
function*stairs(){
  const path=()=>steps.filter(s=>s.open),bold=T('bold');let l=path();if(!l.length)return;
  const dare=clamp(.2+bold*.6+T('curious')*.3+feel.play*.25-T('lazy')*.25+some(-.25,.25),.1,1),goal=Math.max(0,Math.ceil(dare*l.length)-1),v=(feel.play>.6||T('play')>.65?3.2:2.4)*some(.9,1.1);
  note('you went to the stairs');
  if(!on()?.step){const s=l[0];yield*reach({x:(s.a+s.b)/2,y:s.y,id:s.id},v>3?'trot':'walk');if(!on()?.step)return} // to the first, from wherever it is
  for(let k=0;k<16;k++){l=path();const at=on()?.step,i=l.indexOf(at);if(!at||i<0||i>=goal||flight?.shut)break;
    let j=i+1;if(j<goal&&Math.random()<bold*.4&&Math.abs(l[j+1].y-b.at.y)<4.2)j++; // the next, or, if it dares, the one after
    const f=b.floors.find(q=>q.step===l[j]);if(!f)break;
    if(!(yield*hop(f,v))){if(Math.random()<bold*.7)continue;break} // missed: a bold one tries again
    felt('stairs');if(j<goal)yield*linger()}
  const at=on()?.step;if(!at)return;if(flight)flight.went++;
  note(path().every(s=>s.y<=at.y+.01)?'you went up to the top of the stairs':'you went some way up the stairs');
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

/* Zoomies, a game the person starts (from the menu, or by asking it). It runs
   along the bottom of the screen and they make it jump (Space, ↑ or a click;
   held, higher) and duck (↓; in the air, down faster) past what comes: a
   cucumber, a box it may also land on, a pile of boxes to climb, a robot vacuum
   on its rounds, birds high and low, and fish to catch. Faster and faster, until
   it runs into something. The world goes by under it: it stays where it started
   on the screen, while its body really runs, jumps and falls. Its best run stays
   in its soul. */
const KIND={cucumber:{w:.8,h:.27},box:{w:1.1,h:.88,top:1},tower:{w:1.1,h:1.76,top:1},vacuum:{w:1.24,h:.36,vx:-2.4},bird:{w:.64,h:.36,vx:-1.7},fish:{w:.4,h:.3,treat:1}};
const WHAT={cucumber:'a cucumber',box:'a box',tower:'a pile of boxes',vacuum:'a robot vacuum',bird:'a bird'};
const HIT=[0,1,2,3,4,7,8,11,12,15,16,19,20]; // what it runs into things with: body, head, lower legs; not its tail
let thingN=0;
const score=()=>game&&{phase:game.phase,stage:game.stage,m:Math.floor(game.dist||0),fish:game.fish||0,best:soul?.best||0,record:!!game.record,what:game.what||''};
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
    dist:0,fish:0,things:[],record:false,what:'',press:0,lift:null,held:false,cut:false,duck:false,told:-1,floors:[g.floors[0]]});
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
  g.speed=Math.min(g.top,g.speed+dt*(g.speed<9?.12:.06)); // from a trot to a gallop in a minute and a quarterfeel.play=Math.max(0,feel.play-dt*.02);feel.rest=Math.min(1,feel.rest+dt*.003);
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
  for(const o of g.things)if(o.treat&&!o.got){const cy=o.y+o.bob+o.h/2;if([4,2].some(i=>(b.x[i*3]-o.x)**2+(b.x[i*3+1]-cy)**2<.3)){o.got=now;o.until=now+.25;g.fish++;host.emote('+1');say('mew')}}
  g.dist=(b.at.x-g.x0)/4;const k=Math.floor(g.dist)*1000+g.fish;if(k!==g.told){g.told=k;host.game?.(score())} // a unit is a quarter of a metre
  const o=g.things.filter(q=>!q.got&&q.x+q.w/2>b.at.x+.2).sort((p,q)=>p.x-q.x)[0]; // its eyes on what comes
  aim=o&&o.x-b.at.x<7?[o.x,o.y+o.bob+o.h*.6,0]:[b.at.x+6,b.at.y+.5,0];to.ear=[.05,0];to.pupil=.95;to.lid=1;to.mouth=g.speed>10?.1:0;
  cam=b.at.x-g.home}
function crash(hit){const g=game,o=hit.o;Object.assign(g,{phase:'over',at:now,what:o.kind});
  for(let i=0;i<b.N;i++)b.v[i*3]*=.45; // what it ran into takes most of its speed
  b.impulse(hit.i,-Math.min(g.speed,10)*.4,3,some(-.4,.4));b.collapse(.9);w.speed=0;b.hurry=false;w.reach=[null,null,null,null];aim=null;
  const m=Math.floor(g.dist);g.record=Soul.ran(soul,m,g.fish);host.keep?.();
  note(`you played Zoomies with them: you ran ${m} m, and then into ${WHAT[o.kind]}`);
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
  Object.assign(g,{phase:'ready',dist:0,fish:0,record:false,what:''});start('anew');host.game?.(score())}
function hush(){const g=game;if(g?.phase==='run'){g.phase='pause';g.paused=now;host.game?.(score())}}
function resume(){const g=game;if(g?.phase==='pause'){g.phase='run';g.press=0;g.held=false;host.game?.(score())}}
// Done: back to its own life where it stands, and a run cut short still counts.
function quit(){const g=game;if(!g)return;game=null;
  if(g.phase==='run'||g.phase==='pause'){const m=Math.floor(g.dist);if(m>0){Soul.ran(soul,m,g.fish);host.keep?.();note(`you played Zoomies with them: you ran ${m} m`)}}
  b.shift(-cam);cam=0;world();kits.forEach(c=>c.new=true);w.speed=0;b.hurry=false;deed=null;name='';then=null;start(feel.rest>.6?'loaf':pick(['wash','sit','stretch']));host.game?.({phase:'off'})}
function press(down){const g=game;
  if(!down){g.held=false;if(g.lift!=null)g.cut=true;return}
  if(g.phase==='ready')begin();else if(g.phase==='over')retry();else if(g.phase==='pause')resume();else if(g.phase==='run'){g.press=now;g.held=true}}
function duck(down){const g=game;if(g.phase!=='run')return;g.duck=down;if(down&&(b.flying()||b.mode!=='ground'))b.dive(6)}
// Soft shadows of what is on the ground, and fainter ones of what flies.
const shades=()=>game.things.filter(o=>!o.until&&!o.treat).map(o=>[o.x,0,o.kind==='bird'?.3:o.w*.5,(o.kind==='bird'?.5:.9)*Math.exp(-(o.y-game.y0)*.9)]).sort((p,q)=>Math.abs(p[0]-b.at.x)-Math.abs(q[0]-b.at.x)).slice(0,9);

const DEEDS={sit,wash,scratch,stretch,yawn:stretch,loaf,nap,flop,roll,chase:circle,zoom,walk,climb,play,type,sniff,joy,hello,ask,nag,fret,ready,thanks,notice,stopped,puzzled,huff,purr,dizzy,dance,spy,stairs,descend,down,come,anew,look:function*(){yield*sit(3)},run:zoom,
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
function places(){const m=new Map,f0=b.floors[0],seen={};const add=(n,x,f)=>{if(!m.has(n))m.set(n,{x:clamp(x,f.a+1,f.b-1),id:f.id,y:f.y})};
  [['left',f0.a+1.5],['middle',(f0.a+f0.b)/2],['right',f0.b-1.5]].forEach(([n,x])=>add(`the bottom of the screen, ${n}`,x,f0));
  b.floors.filter(f=>f.id&&!f.step&&f.b-f.a>2.2&&route(f)).slice(0,12).forEach(f=>{const a=f.app||'a';seen[a]=(seen[a]||0)+1;add(`the top of the ${a} window${seen[a]>1?' ('+seen[a]+')':''}`,(f.a+f.b)/2,f)});
  // The stairs, by their order on the way up: the first is the one nearest to where they start.
  const up=b.floors.filter(f=>f.step&&!flight?.shut&&route(f)),top=up.reduce((m,f)=>f.y>(m?.y??-1e9)?f:m,null);
  up.forEach((f,i)=>add(`step ${i+1} of the ${up.length} stairs${f===top?', the highest':''}`,(f.a+f.b)/2,f));
  return m}
const target=at=>at==='you'?person:at==='pointer'?pointer:at==='up'?()=>eye(0,4):at==='down'?()=>eye(0,-3):spots.has(at)?(p=>()=>[p.x,p.y+.3,0])(spots.get(at)):null;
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
    const d=1.6+(c.y-f.y)*.3,ends=[[c.a-d,lo],[c.b+d,hi]].filter(([x])=>x>=f.a+.6&&x<=f.b-.6).sort((p,q)=>Math.abs(p[1]-b.at.x)-Math.abs(q[1]-b.at.x));if(!ends.length)return false;[land,off]=ends[0];over=.35}
  else if(ta<=hi&&tb>=lo){land=clamp(b.at.x,Math.max(ta,lo),Math.min(tb,hi));off=clamp(land+(b.at.x<land?-1.2:1.2),lo,hi)} // above it: up through it, as through any floor
  else if(tb<lo){land=tb;off=lo}else{land=ta;off=hi}
  if(f.y>b.at.y&&!f.step&&!(ta<=hi&&tb>=lo))land+=land>b.at.x?.8:-.8; // a leap up falls short: aim further in
  if(Math.abs(off-b.at.x)>.3)yield*go(off,v);
  if(Math.abs(land-b.at.x)>4.5)return false;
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
    if(m.do==='go'||m.do==='jump'){const p=spots.get(m.at);if(p)yield*reach(p,m.do==='jump'?'trot':m.how);else if(m.do==='jump'&&roam&&!CALM)yield*jump(b.at.x,b.at.y,.7)}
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
function start(n,...a){if(!DEEDS[n])return;if(n==='bat'||n==='hunt')felt('play');asleep=false;if(laptop&&n!=='type')laptop.until??=now+.3;if(name==='play'&&ball)ball.until=now+1;name=n;deed=DEEDS[n](...a);aim=null;w.reach=[null,null,null,null];w.tilt=w.nod=0;b.hurry=false;to.mouth=to.puff=0;wake()}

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
  // Stairs that are out draw the bold and the curious, less each time; the lazy may let them be.
  if(roam&&!calm&&flight&&!flight.shut&&steps.some(s=>s.open))l.push(['stairs',(.3+feel.play*.5+feel.look*.4)*(.25+T('bold')+T('curious')*.5)*(1-T('lazy')*.4)*2/(1+flight.went*.8)]);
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
function props(dt){things=[];if(game?.things)game3d();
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
function again(){const lively=b.pin||b.mode!=='ground'||b.speed>.3||b.motion>.2||ball||mouse.near||name==='purr'||name==='type'||game?.phase==='run'||game?.phase==='over'||kits.some(c=>c.run||c.b.mode!=='ground')||steps.some(s=>s.seen&&!s.open&&!s.gone);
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
function think(dt){need(dt);stairsTick(dt);
  const m=mouse;m.play=Math.max(0,m.play-dt*.5);const d=hyp(X(m.x)-b.x[6]+cam,Y(m.y)-b.x[7]);m.near=d<1.7&&now-m.at<4&&!game;m.d=d;
  if(b.pin){w.posture='hang';w.speed=0;aim=person();if(purring){purring=false;host.purr?.(false)}return}
  if(game?.phase==='run'){race(dt);w.gaze=aim;return} // in a run the game moves it, not its deeds
  if(b.mode==='air'&&!['leap','climb','joy','ready','hunt','play','will','spy','stairs','descend','down','come','anew','ouch'].includes(name)&&name!=='fall'){name='fall';deed=fall()}
  // Teased with the mouse, it can't help itself.
  if(m.play>.75&&!game&&!CALM&&!asleep&&!host.talking()&&!QUICK.has(name)&&name!=='bat'&&name!=='hunt'&&b.mode==='ground'){m.play=.2;if(d<1.6)start('bat');else if(d<5&&roam&&Y(m.y)<b.at.y+2&&!on()?.step)start('hunt')}
  if(m.near&&b.speed>.5&&!['bat','hunt','fall','zoom','climb','leap','joy','ready','nag','fret','will','stairs','descend','down'].includes(name))start('sit',4);
  if(!deed||deed.next().done){deed=null;if(then){const n=then;then=null;start(...n)}else next()}
  const pr=name==='purr'&&now<calmTo;if(pr!==purring){purring=pr;host.purr?.(pr,pan())}
  w.gaze=aim||watchIt}
/* The edge it stands on is a line, and the camera looks down on it a little: what
   stands further forward draws lower. The edge is put at the front of what is on it,
   its paws or a laptop before it, so nothing hangs over the edge, or below the screen. */
let fr=null;
function edgeZ(){let z=b.at.z+.14;if(laptop&&!(laptop.until<now))z=Math.max(z,laptop.z+.34*Math.abs(Math.sin(laptop.yaw))+.46*Math.abs(Math.cos(laptop.yaw)));if(ball)z=Math.max(z,.1+.22);/* the yarn rolls at depth .1 */
  fr=fr==null||!Number.isFinite(fr)||b.mode!=='ground'?z:fr+(z-fr)*.06;return fr}
function render(){
  // In a game the picture is the stage: its ground stays where it is, and the world goes by.
  const c=b.com(),o=host.origin(),st=game?.stage,g=st?game.y0:base??b.at.y,oy=g+(Y(o[1])-g-(st?.3:edgeZ())*Math.sin(.20))/Math.cos(.20);// o: the world point in the middle of the canvas, in points. The camera looks down a little: the line it stands on, at its own depth, is put exactly on the edge
  loose+=((b.pin?.25:b.limp>0?1:0)-loose)*.2;
  if(!lost)fur.draw(b,{x:X(o[0])+cam,y:oy,shades:st&&shades(),floor:st&&g,scale:S*(devicePixelRatio||1),ground:b.ground(c[0],c[1]),ears:face.ears,look:face.look,pupil:face.pupil,lids:face.lids,smile:face.smile,mouth:face.mouth,puff:face.puff,loose,cap:host.cap?.(),capAt:hat,things,kits:litter(),layers:16,wind:[clamp(-(b.vx??0)*.03-Math.cos(b.yaw)*b.speed*.05,-.8,.8),clamp(-(b.vy||0)*.02*(b.mode==='air'),-.6,.6),0]});}

b.onland=v=>{feel.play-=.02;hatV[0]+=v*.2;if(v>26&&name==='fall'){start('dizzy')}};
return{b,feel,face,mouse,
  size(s,wide,high){S=s;const d=devicePixelRatio||1;fur.size(Math.round(wide*d),Math.round(high*d));world()},
  screen(v){const moved=v.x!==scr.x||v.y!==scr.y||v.w!==scr.w||v.h!==scr.h;scr={...v};if(moved&&placed){clear();if(game)quit()}world()}, // stairs and a stage belong to the screen they came out on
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
  crew,roam(v){roam=v;if(!v){if(['walk','climb','play','zoom','leap','hunt','stairs','spy'].includes(name))start('sit');fold()}},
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
  // Stairs out now, asked for; and Zoomies: open, then what the person presses.
  stairs:()=>raise(true),
  game(cmd,v){if(cmd==='open'){const ok=zoomies();wake();return ok}if(!game)return false;
    if(cmd==='jump')press(v!==false);else if(cmd==='duck')duck(!!v);else if(cmd==='pause')hush();else if(cmd==='resume')resume();else if(cmd==='again')retry();else if(cmd==='close')quit();
    wake();return true},
  playing:()=>score()||null}};
