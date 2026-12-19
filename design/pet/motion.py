"""Draw the pet's motion clips as transparent sprite sheets.

python3 motion.py <duck|otter|cat> <out dir> [frame size]   (needs Chrome)
Each clip starts and ends in the resting pose, so any clip can follow any other.
"""
import json, math, os, shutil, subprocess, sys, tempfile, urllib.parse

HERE = os.path.dirname(os.path.abspath(__file__))
CHROME = os.environ.get('CHROME', '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome')
FPS, TAU = 24, 2 * math.pi
NAMES = ('roll pitch yaw drop armL armR squash hop eyes happy mouth tail lean capRoll capLift state '
         'prop phase reachL reachR footL footR turn dangle fx fxid shift').split()

def ease(x): x = min(max(x, 0), 1); return x * x * (3 - 2 * x)
def bump(t, a, b, c, d): return ease((t - a) / (b - a)) * (1 - ease((t - c) / (d - c)))
def blink(t, at): return 1 - bump(t, at, at + .07, at + .09, at + .2)

def breath(t, n, deep=1): return .014 * deep * (1 - math.cos(TAU * n * t)) / 2

def idle(t, d):
    u = t / d
    return dict(squash=breath(u, 2), drop=.012 * (1 - math.cos(2 * TAU * u)) / 2, roll=.05 * math.sin(TAU * u),
                tail=.05 * math.sin(2 * TAU * u), eyes=min(blink(t, 1.1), blink(t, 3.0)),
                armL=.35 + .05 * math.sin(2 * TAU * u), armR=.35 + .05 * math.sin(2 * TAU * u))
def look(t, d):
    a, b = bump(t, .2, .55, 1.2, 1.6), bump(t, 1.35, 1.8, 2.5, 3.0)
    return dict(yaw=.50 * a - .48 * b, roll=-.06 * a + .12 * b, pitch=-.05 * b, squash=breath(t / d, 2),
                eyes=min(blink(t, .3), blink(t, 1.5), blink(t, 2.6)), tail=.08 * math.sin(2 * TAU * t / d),
                lean=.03 * a - .03 * b, capRoll=.04 * a - .04 * b)
def over(x, k=1.7):  # arrives past the mark, then settles
    x = min(max(x, 0), 1) - 1; return 1 + (k + 1) * x ** 3 + k * x * x
def jumps(t, hops, start, end):
    o = dict(squash=0, hop=0, capLift=0)
    for at, h, w in hops:
        x = (t - at) / w
        if 0 <= x <= 1:
            o['hop'] = h * 4 * x * (1 - x); o['capLift'] = h * .45 * max(0, math.sin(math.pi * x)) ** 2
        o['squash'] += .20 * bump(t, at - .16, at - .05, at - .04, at + .05)
    o['squash'] += .17 * bump(t, end, end + .06, end + .07, end + .3) - .08 * (o['hop'] > .03)
    return o

# What it does while agents work: one, two, or many sessions.
def type_(t, d):  # at a low desk, turned so that the paws on the keys can be seen
    u = TAU * t / d; k = math.sin(7 * u); up = bump(t, d * .62, d * .68, d * .80, d * .87)  # a glance at you
    return dict(prop=1, turn=.68, yaw=.10 + .05 * math.sin(u) + .32 * up, pitch=.20 + .02 * math.sin(2 * u) - .14 * up, roll=.03 * math.sin(u) - .05 * up,
                armL=-.42, armR=-.42, reachL=1.12 + .17 * k, reachR=1.12 - .17 * k, footL=-.6, footR=-.6,
                squash=.02 + .012 * math.cos(14 * u), tail=.14 * math.sin(2 * u), eyes=blink(t, .7), capRoll=.02 * k)
def groove(t, d):
    u = TAU * t / d; beat = abs(math.sin(2 * u))
    return dict(prop=2, fx=1, fxid=4, phase=t / d, lean=.15 * math.sin(u), roll=-.22 * math.sin(u), hop=.07 * beat, squash=.11 * (1 - beat), happy=1,
                armL=.75 + .65 * math.sin(u), armR=.75 - .65 * math.sin(u), tail=.22 * math.sin(u), footL=max(0, math.sin(u)) * .7, footR=max(0, -math.sin(u)) * .7, yaw=.12 * math.sin(u))
def juggle(t, d):
    u = TAU * t / d * 3
    return dict(prop=3, phase=t / d, armL=-.05, armR=-.05, reachL=1.25 + .42 * math.sin(u), reachR=1.25 + .42 * math.sin(u + 2.2), pitch=-.20 + .04 * math.sin(u), yaw=.13 * math.sin(u),
                roll=.08 * math.sin(u), lean=.05 * math.sin(u), squash=.03 + .03 * math.sin(u), tail=.15 * math.sin(u), mouth=.55, eyes=1.12, footL=.35 * max(0, math.sin(u)), footR=.35 * max(0, -math.sin(u)))
# What it does when something happens.
def ask(t, d):
    up = bump(t, .30, .48, 2.15, 2.4); w = math.sin(TAU * 3.2 * (t - .4))
    return dict(jumps(t, [(.16, .20, .34)], 0, .5), fx=over((t - .28) / .28) * (1 - ease((t - 2.1) / .25)) if t > .28 else 0, fxid=1, phase=t / 1.2,
                armR=.35 + up * (2.05 + .50 * w), armL=.35 + .5 * up, roll=-.22 * up, lean=-.09 * up + .02 * w * up, mouth=up * (.65 + .35 * w), eyes=1 + .2 * up, tail=.18 * up * w, capRoll=.07 * up)
def hop(t, d):
    joy = bump(t, .10, .22, 1.5, 1.85); s = math.sin(TAU * 4 * t)
    return dict(jumps(t, [(.20, .26, .40), (.70, .20, .36), (1.14, .12, .28)], .2, 1.42), fx=min(1, t / 1.7), fxid=2, phase=t / 2, armL=.35 + 2.05 * joy + .22 * s * joy, armR=.35 + 2.05 * joy - .22 * s * joy,
                happy=1 if .14 < t < 1.75 else 0, mouth=joy, tail=.25 * joy * s, roll=.12 * joy * math.sin(TAU * 1.1 * t), footL=.5 * joy * max(0, s), footR=.5 * joy * max(0, -s))
# What it does when you touch it.
def held(t, d):
    u = TAU * t / d; k = math.sin(3 * u)
    return dict(squash=-.12, dangle=.09, armL=1.75 + .22 * math.sin(2 * u), armR=1.75 - .22 * math.sin(2 * u), footL=.6 * k, footR=-.6 * k, eyes=1.25, mouth=.7, roll=.05 * math.sin(u), tail=-.18 + .10 * k, drop=-.02)
def land(t, d):
    k = math.exp(-5 * t) * math.cos(15 * t)
    return dict(squash=.30 * k * (1 - ease((t - .5) / .2)), armL=.35 + 1.0 * max(0, k), armR=.35 + 1.0 * max(0, k), eyes=1, happy=2 if t < .2 else 0, capLift=.16 * max(0, math.sin(math.pi * min(1, t / .35))), drop=.05 * max(0, k))
def poke(t, d):
    k = bump(t, 0, .07, .28, .6)
    return dict(squash=.16 * k, lean=.16 * k, roll=.18 * k, happy=2 if .02 < t < .42 else 0, armL=.35 + .9 * k, armR=.35 + .9 * k, capLift=.10 * math.sin(math.pi * min(1, t / .4)), tail=.2 * k)
def huff(t, d):
    k = bump(t, .1, .3, 1.9, 2.3); st = math.sin(TAU * 4 * t)
    return dict(turn=-.75 * k, yaw=-.25 * k + .35 * bump(t, 1.05, 1.2, 1.45, 1.6), pitch=-.10 * k, squash=.05 * k + .03 * k * max(0, st), armL=.35 - .55 * k, armR=.35 - .55 * k, reachL=.9 * k, reachR=.9 * k,
                eyes=1 - .5 * k, footR=.5 * k * max(0, st), tail=.12 * k * st)
def purr(t, d):
    u = TAU * t / d
    return dict(happy=1, fx=1, fxid=3, phase=t / d, roll=-.17 + .07 * math.sin(u), pitch=-.06, lean=-.05 + .03 * math.sin(u), squash=.02 + .02 * math.cos(2 * u), tail=.16 * math.sin(2 * u), mouth=.35, armL=.30, armR=.30)
def dizzy(t, d):
    u = TAU * t * 1.25; k = 1 - ease((t - 1.6) / .4)
    return dict(happy=2 if k > .4 else 0, fx=k, fxid=5, phase=t / 1.0, roll=.20 * math.sin(u) * k, pitch=.14 * math.cos(u) * k, lean=.10 * math.sin(u + .8) * k, armL=.35 + .6 * k, armR=.35 + .6 * k, mouth=.4 * k)
def flop(t, d):  # out of limit: sways, topples, sees stars, gets up again
    sway = bump(t, 0, .35, .4, .6); k = over((t - .5) / .3, 1.2) * (1 - ease((t - 2.9) / .5)) if t > .5 else 0; on = .72 < t < 2.9
    return dict(lean=1.38 * k - .16 * sway, shift=-.80 * k, hop=.31 * max(0, min(k, 1)), roll=-.10 * sway - .42 * k, happy=2 if .45 < t < 3.0 else 0, eyes=1 + .2 * sway, armL=.35 + 1.1 * k + .8 * sway, armR=.35 + .5 * k + .8 * sway,
                footL=.5 * k, footR=-.3 * k, squash=.10 * bump(t, .78, .84, .86, 1.05) + .02 * math.sin(TAU * t) * on, capLift=.22 * bump(t, .70, .82, .84, 1.0), tail=-.15 * k + .10 * on * math.sin(TAU * 1.2 * t),
                fx=bump(t, .9, 1.1, 2.6, 2.9), fxid=5, phase=t / 1.4, mouth=.6 * k)
def walk(sign):
    def f(t, d):
        u = TAU * t / d
        return dict(turn=sign * 1.0, lean=.10 * math.sin(u), roll=-.08 * math.sin(u), hop=.045 * abs(math.sin(u)), footL=.95 * math.sin(u), footR=-.95 * math.sin(u), reachL=-.55 * math.sin(u), reachR=.55 * math.sin(u), tail=.15 * math.sin(u), capRoll=.04 * math.sin(u))
    return f
# What it does for itself, between spells of work.
def wash(t, d):  # licks a paw, rubs its cheek with it, three times
    on = bump(t, .05, .35, 2.5, 2.9); r = math.sin(TAU * 1.15 * (t - .3)); dip = max(0, r)
    return dict(armL=.35 + (.55 + .35 * r) * on, reachL=(2.3 - .35 * r) * on, pitch=(.10 + .10 * dip) * on, roll=-(.14 + .14 * r) * on, yaw=-.16 * on, lean=-.03 * on,
                happy=1 if .3 < t < 2.55 else 0, mouth=.35 * on * dip, tail=.16 * on * math.sin(TAU * .8 * t), squash=.02 * on + .015 * on * r, capRoll=.04 * on * r)
def stretch(t, d):
    dn, up = bump(t, .05, .35, .45, .75), bump(t, .6, 1.05, 1.6, 2.05); sh = math.sin(TAU * 9 * t) * bump(t, 1.0, 1.15, 1.45, 1.6)
    return dict(squash=.14 * dn - .14 * up, armL=.35 + 2.2 * up - .3 * dn, armR=.35 + 2.2 * up - .3 * dn, pitch=.08 * dn - .20 * up, lean=.10 * up * math.sin(TAU * .9 * (t - .6)), roll=.02 * sh,
                eyes=1 - .9 * max(up, .5 * dn), mouth=1.0 * up, tail=.25 * up + .03 * sh, hop=.02 * up, capRoll=.06 * up)
def chase(t, d):  # after its own tail: two turns, then a wobble
    k = ease((t - .25) / 1.55); go = bump(t, .2, .4, 1.6, 1.85); u = TAU * 5 * t; wob = math.exp(-5 * max(0, t - 1.8)) * math.sin(16 * max(0, t - 1.8)) * (1 - ease((t - 2.2) / .2))
    return dict(turn=TAU * 2 * k, lean=.16 * go + .10 * wob, roll=-.12 * go - .12 * wob, yaw=-.35 * bump(t, .0, .18, 1.5, 1.8), hop=.06 * go * abs(math.sin(u)), footL=.7 * go * math.sin(u), footR=-.7 * go * math.sin(u),
                armL=.35 + .8 * go, armR=.35 + .8 * go, eyes=1 + .15 * go, mouth=.6 * go, tail=.30 * go, capRoll=.08 * go)
def hello(t, d):
    k = bump(t, .05, .25, 1.35, 1.65); w = math.sin(TAU * 3 * t)
    return dict(armL=.35 + k * (1.60 + .38 * w), roll=.15 * k + .03 * w * k, lean=.05 * k, happy=1 if .25 < t < 1.2 else 0, mouth=.7 * k, tail=.15 * k * w, squash=breath(t / d, 1))
def crouch(t, d):  # sights it, wiggles, ready to leap
    k = ease(t / .25); w = math.sin(TAU * 3.5 * t) * bump(t, .25, .4, .85, 1.0)
    return dict(squash=.20 * k, pitch=.10 * k, lean=.07 * w, roll=-.05 * w, yaw=.10 * w, armL=.35 - .4 * k, armR=.35 - .4 * k, reachL=.5 * k, reachR=.5 * k, eyes=1 + .2 * k, tail=.30 * w, drop=.04 * k)
def leap(sign):
    def f(t, d):
        u = TAU * t / d
        return dict(turn=sign * .9, squash=-.11, dangle=.05, pitch=-.10, reachL=1.2 + .1 * math.sin(u), reachR=1.2 - .1 * math.sin(u), armL=.5, armR=.5, footL=-.8, footR=-.6, eyes=1.15, mouth=.8, tail=.22 + .05 * math.sin(u), capLift=.10)
    return f
def gaze(t, d):  # not a film: 11 steps across by 5 up, eyes open then shut
    i = round(t * FPS); x, y, shut = i % 11, i // 11 % 5, i >= 55
    return dict(yaw=(x - 5) / 5 * .62, pitch=(2 - y) / 2 * -.24, roll=(x - 5) / 5 * -.07, lean=(x - 5) / 5 * .03, turn=(x - 5) / 5 * .14, eyes=0 if shut else 1, capRoll=(x - 5) / 5 * .03)
NOD = dict(pitch=.20, drop=.07, roll=.09, eyes=0, capRoll=.10, armL=.22, armR=.22)
def mix(k, o): return {n: (1 if n == 'eyes' else .35 if n[:3] == 'arm' else 0) * (1 - k) + k * v for n, v in o.items()}
def doze(t, d):
    k = ease(t / 1.5); s = mix(k, NOD); dip = .09 * bump(t, .5, .8, .95, 1.15)
    return dict(s, pitch=s['pitch'] + dip, eyes=max(0, 1 - 1.15 * ease(t / 1.1) + .35 * bump(t, .8, 1.0, 1.05, 1.3)))
def sleep(t, d):
    b = (1 - math.cos(TAU * t / d)) / 2
    return dict(NOD, squash=.034 * b, drop=.07 + .02 * b, pitch=.20 + .035 * b)
def wake(t, d):
    s = mix(1 - ease(t / .7), NOD); st = bump(t, .5, .9, 1.2, 1.6)
    return dict(s, eyes=ease((t - .15) / .35) * blink(t, .75), armL=s['armL'] + 1.7 * st, armR=s['armR'] + 1.7 * st, squash=-.05 * st, mouth=.8 * st)
# One per session, beside the pet: a small one in a swim ring. The last pose value is the ring's colour.
def paddle(t, d):
    u = TAU * t / d
    return dict(hop=.035 * math.sin(2 * u), lean=.09 * math.sin(u), roll=-.07 * math.sin(u), eyes=blink(t, .9), state=1)
def call(t, d):
    u = TAU * t / d
    return dict(hop=.05 * abs(math.sin(u)), lean=-.06, roll=-.12, armR=2.1 + .45 * math.sin(3 * u), mouth=.5 + .5 * math.sin(3 * u), eyes=1, state=2)
def asleep(t, d):
    b = (1 - math.cos(TAU * t / d)) / 2
    return dict(hop=.02 * b, pitch=.10 + .04 * b, drop=.0 + .02 * b, roll=.10, eyes=0, squash=.03 * b, state=3)
PUPS = {'pup-working': (paddle, 2), 'pup-asks': (call, 1.5), 'pup-stopped': (asleep, 3)}
CLIPS = dict(gaze=(gaze, 110 / FPS), type=(type_, 3), groove=(groove, 2), juggle=(juggle, 1.5), ask=(ask, 2.5), hop=(hop, 2), look=(look, 3.2), held=(held, 1), land=(land, .75),
             poke=(poke, .65), huff=(huff, 2.4), flop=(flop, 3.6), purr=(purr, 1.6), dizzy=(dizzy, 2), right=(walk(1), .8), left=(walk(-1), .8), doze=(doze, 1.6), sleep=(sleep, 3), wake=(wake, 1.8),
             wash=(wash, 3), stretch=(stretch, 2.2), chase=(chase, 2.4), hello=(hello, 1.75), crouch=(crouch, 1), leapright=(leap(1), .5), leapleft=(leap(-1), .5))

def pose(o):
    o = dict(dict(armL=.35, armR=.35, eyes=1), **o)
    return [round(o.get(n, 0), 4) for n in NAMES] + [0]

def shoot(out, tiles, w, h):
    url = f'file://{HERE}/render-motion.html#' + urllib.parse.quote(json.dumps(dict(w=w, h=h, aa=2, tiles=tiles)))
    for _ in range(4):  # Chrome sometimes gives up on a long drawing
        prof = tempfile.mkdtemp()
        r = subprocess.run([CHROME, '--headless=new', '--use-angle=metal', '--ignore-gpu-blocklist', '--disable-gpu-watchdog', f'--user-data-dir={prof}',
                        '--default-background-color=00000000', f'--window-size={w},{h}', '--hide-scrollbars', '--virtual-time-budget=1500',
                        f'--screenshot={out}', url], capture_output=True, timeout=560)
        shutil.rmtree(prof, ignore_errors=True)
        if r.returncode == 0 and os.path.exists(out): return
    sys.exit(f'could not draw {out}: Chrome exited with {r.returncode}')

def main():
    kind, out, size = sys.argv[1], os.path.abspath(sys.argv[2]), int(sys.argv[3]) if len(sys.argv) > 3 else 256
    only = sys.argv[4].split(',') if len(sys.argv) > 4 else [*CLIPS, *PUPS]
    k = ['duck', 'otter', 'cat'].index(kind); os.makedirs(out, exist_ok=True); cols = 8
    root = size
    for name in only:
        size = root // 2 if name in PUPS else root  # small on screen
        if os.path.exists(f'{out}/{kind}-{name}.png'): continue
        f, d = {**CLIPS, **PUPS}[name]; n = round(d * FPS)
        tiles = [dict(x=i % cols * size, y=i // cols * size, s=size, k=k, p=pose(f(i / FPS, d))) for i in range(n)]
        shoot(f'{out}/{kind}-{name}.png', tiles, cols * size, -(-n // cols) * size)
        print(kind, name, n, 'frames', os.path.getsize(f'{out}/{kind}-{name}.png') // 1024, 'KB', flush=True)
def ship(kind, src):
    """Put drawn sheets into the app. A whole sheet takes up to 29 MB of memory once
    decoded, so each row of 8 frames is a picture of its own, one after another in
    the clip's file (every WebP starts with its length)."""
    to = f'{HERE}/../../crates/fleet-tray/pets'; os.makedirs(f'{to}/{kind}', exist_ok=True)
    for name, (_, d) in {**CLIPS, **PUPS}.items():
        sheet = f'{src}/{kind}-{name}.png'; cell = int.from_bytes(open(sheet, 'rb').read(24)[16:20], 'big') // 8
        w = 8 * (128 if name in PUPS else 256); rows = b''
        for r in range(-(-round(d * FPS) // 8)):
            rows += subprocess.run(['cwebp', '-quiet', '-m', '6', '-q', '70', '-alpha_q', '70',
                                    '-crop', '0', str(r * cell), str(8 * cell), str(cell), '-resize', str(w), '0',
                                    sheet, '-o', '-'], check=True, stdout=subprocess.PIPE).stdout
        open(f'{to}/{kind}/{name}.webp', 'wb').write(rows)
    n = json.dumps({k: round(d * FPS) for k, (_, d) in {**CLIPS, **PUPS}.items()})  # frames in each
    open(f'{to}/clips.json', 'w').write(n + '\n')
    open(f'{HERE}/clips.js', 'w').write(f'window.CLIPS = {n}\n')
if __name__ == '__main__': ship(*sys.argv[2:4]) if sys.argv[1] == 'ship' else main()
