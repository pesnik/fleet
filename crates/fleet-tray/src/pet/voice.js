/* Its voice: real cats (`sounds/README.md`), a little different every time.

   The person chooses how much of it they want: nothing (`off`), only when work
   needs them (`needs`), or everything it has to say (`all`). Whatever they chose
   it is quiet while the app says so: "Quiet for an hour", or somebody is using
   the microphone. A quiet cat still opens its mouth.

   The sound device is only held while there is something to hear. */
const Voice = ({ sounds, fault }) => {
  // Which recordings a word has, how loud it is, and how long it takes when it is silent.
  const WORDS = {
    ask: { of: ['meow1', 'meow2', 'meow3'], gain: .5, secs: .7 },
    low: { of: ['low'], gain: .42, secs: 1.1 },
    trill: { of: ['trill'], gain: .4, secs: .55 },
    mew: { of: ['mew1', 'mew2'], gain: .26, secs: .55 },
    hiss: { of: ['hiss'], gain: .3, secs: .75 },
  };
  // Work that needs the person; everything else is only its life.
  const NEEDS = 'needs', LOOP = 1.63, GAP = .25;
  let mode = 'off', quiet = false, busy = false, pitch = 1, ctx = null, closing = 0, last = '', until = 0, purring = null;
  const made = {}, some = (a, b) => a + Math.random() * (b - a);

  const may = why => !quiet && !busy && (mode === 'all' || mode === 'needs' && why === NEEDS);
  function bytes(n) { const s = atob(sounds[n]), a = new Uint8Array(s.length); for (let i = 0; i < s.length; i++) a[i] = s.charCodeAt(i); return a.buffer }
  // Made into sound once, without opening the device.
  const sound = n => made[n] ??= new OfflineAudioContext(1, 1, 44100).decodeAudioData(bytes(n));
  const device = () => { clearTimeout(closing); return ctx ??= new AudioContext() };
  const rest = () => { clearTimeout(closing); closing = setTimeout(() => { if (!purring && ctx) { ctx.close(); ctx = null } }, 2500) };

  async function play(n, { gain, rate, pan }) {
    const buffer = await sound(n), c = device(), s = c.createBufferSource(), g = c.createGain(), p = c.createStereoPanner();
    if (c.state === 'suspended') await c.resume();
    s.buffer = buffer; s.playbackRate.value = rate; g.gain.value = gain; p.pan.value = pan;
    s.connect(g).connect(p).connect(c.destination); s.start(); s.onended = rest;
    return { s, g, c };
  }
  const trouble = e => { rest(); fault?.('voice: ' + (e?.message || e)) };

  /* Say a word. `why`: 'needs' when work needs the person. Tells how long its mouth
     is open. One thing at a time: a second word waits for no one, it isn't said. */
  function say(word, { why = '', pan = 0, rate = 1, sure = false } = {}) {
    const w = WORDS[word]; if (!w) return 0;
    const t = performance.now() / 1000; if (t < until && !sure || !sure && !may(why)) return w.secs;
    const of = w.of.filter(n => n !== last || w.of.length < 2); last = of[Math.random() * of.length | 0];
    until = t + w.secs + GAP;
    play(last, { gain: w.gain * some(.85, 1.05), rate: pitch * rate * some(.96, 1.05), pan }).catch(trouble);
    return w.secs / (pitch * rate);
  }
  /* Purring goes on for as long as it is stroked, and fades. */
  function purr(on, pan = 0) {
    if (on && !purring && may('')) {
      const mine = purring = {};
      play('purr', { gain: 0, rate: pitch, pan }).then(({ s, g, c }) => {
        s.loop = true; s.loopStart = .1; s.loopEnd = .1 + LOOP;
        g.gain.setTargetAtTime(.5, c.currentTime, .25);
        mine.stop = () => { g.gain.setTargetAtTime(0, c.currentTime, .18); s.stop(c.currentTime + 1) };
        if (purring !== mine) mine.stop();
      }).catch(e => { purring = null; trouble(e) });
    } else if (!on && purring) { const p = purring; purring = null; p.stop?.() }
  }
  return {
    say, purr,
    mode(v) { mode = v; if (!may('')) purr(false) },
    quiet(v) { quiet = !!v; if (quiet) purr(false) },
    busy(v) { busy = !!v; if (busy) purr(false) },
    /* Every cat has a voice of its own, from who it is; the same every day. */
    whose(name) { let h = 7; for (const c of String(name || '')) h = (h * 31 + c.charCodeAt(0)) % 9973; pitch = .9 + h / 9973 * .22 },
  };
};
if (typeof module !== 'undefined') module.exports = Voice;
