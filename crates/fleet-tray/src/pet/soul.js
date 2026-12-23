/* Its soul: who it is, and what it has lived through with this person.

   Born once, with a name and a temperament of its own, so no two are alike. It
   grows with how it is treated: stroked, played with and talked to, it comes
   closer; pulled by the tail or thrown, it grows warier. A few moments stay with
   it for good. Its mood carries over from one day to the next, and a long time
   apart cools the bond a little.

   The app keeps it in a file on this computer (`pet-soul.json` in Fleet's data
   folder). Its brain reads it, in words, each time the person talks to it. */
const Soul = (() => {
  const NAMES = ['Miso', 'Pip', 'Tofu', 'Biscuit', 'Nori', 'Pepper', 'Mochi', 'Sprout', 'Juniper', 'Pickle',
    'Olive', 'Clover', 'Bean', 'Pebble', 'Maple', 'Fig', 'Sesame', 'Wren', 'Toast', 'Pudding'];
  // Each trait from 0 to 1, and its words at either end.
  const TRAITS = { bold: ['shy', 'bold'], play: ['calm', 'playful'], lazy: ['busy', 'lazy'], warm: ['aloof', 'cuddly'], curious: ['steady', 'curious'] };
  const DAY = 864e5, clamp = (v, a, c) => Math.max(a, Math.min(c, v)), r4 = v => Math.round(v * 1e4) / 1e4;

  function born(t = Date.now(), rnd = Math.random) {
    const traits = {};
    for (const k in TRAITS) traits[k] = r4(clamp(.5 + (rnd() + rnd() - 1) * .5, .08, .92));
    return { v: 1, name: NAMES[Math.floor(rnd() * NAMES.length)], born: t, seen: t, traits, bond: .15, count: {}, last: {},
      moments: [{ t, s: 'you came to live on their screen' }], said: [], feel: null };
  }

  /* What happens to it, and what that does: to the bond, to its temperament, the
     first time it happens, and the counts worth remembering. */
  const EVENTS = {
    stroke: { bond: .006, warm: .002, first: 'the first time they stroked you', every: [10, 100, 1000], many: n => `they had stroked you ${n} times` },
    play: { bond: .008, play: .002, first: 'the first time you played together' },
    talk: { bond: .01, first: 'the first time they talked to you', every: [10, 100, 1000], many: n => `you had talked ${n} times` },
    poke: { bond: -.002 },
    tail: { bond: -.012, warm: -.004, first: 'the first time they pulled your tail' },
    thrown: { bond: -.01, bold: -.004, first: 'the first time they threw you' },
    shaken: { bond: -.025, bold: -.006, warm: -.006, first: 'the time they shook you until you were dizzy' },
    climb: { bold: .002, first: 'the first time you climbed onto a window' },
    stairs: { bold: .002, curious: .001, first: 'the first time you went up stairs that came out on the screen' },
    game: { bond: .008, play: .002, first: 'the first time you played Zoomies together', every: [10, 100], many: n => `you had played Zoomies ${n} times` },
    back: { bond: .003 },
  };
  const TOGETHER = [[1, 'your first whole day together'], [7, 'a week together'], [30, 'a month together'], [100, 'a hundred days together'], [365, 'a year together']];

  /* Something happened. True when it became a moment to keep. */
  function felt(s, e, t = Date.now(), text = '') {
    const E = EVENTS[e];
    if (!s || !E) return false;
    if (e === 'talk' && text) { s.said.push({ t, s: text.slice(0, 90) }); if (s.said.length > 4) s.said.shift() }
    // The same thing again within half a minute is the same moment.
    if (e !== 'talk' && t - (s.last[e] || 0) < 3e4) return false;
    s.last[e] = t;
    const n = (s.count[e] || 0) + 1;
    s.count[e] = n;
    // Closeness comes slower the closer it is; hurt is felt in full.
    s.bond = r4(clamp(s.bond + (E.bond || 0) * (E.bond > 0 ? 1 - s.bond * .6 : 1), 0, 1));
    for (const k in TRAITS) if (E[k]) s.traits[k] = r4(clamp(s.traits[k] + E[k], .05, .95));
    if (n === 1 && E.first) return keep(s, E.first, t);
    if (E.every?.includes(n)) return keep(s, E.many(n), t);
    return false;
  }
  // At most 24 moments; the first, how it came to them, always stays.
  function keep(s, text, t) { s.moments.push({ t, s: text }); if (s.moments.length > 24) s.moments.splice(1, 1); return true }

  /* It wakes up again (the app started): how long were they apart, and how does it
     feel now? Returns its feelings, and a line for what happened lately, if any. */
  function since(s, t = Date.now()) {
    const away = Math.max(0, (t - s.seen) / DAY), f = { rest: .3, play: .4, groom: .2, look: .5, love: .5, ...(s.feel || {}) };
    const h = away * 24;
    f.rest = clamp(f.rest - h * .15, 0, 1); f.play = clamp(f.play + h * .05, 0, 1); f.look = clamp(f.look + h * .1, 0, 1);
    f.love = clamp(f.love - h * .03, .05, 1);
    if (away > .5) s.bond = r4(clamp(s.bond - Math.min(.15, (away - .5) * .02), .1, 1));
    const days = Math.floor((t - s.born) / DAY), was = Math.floor((s.seen - s.born) / DAY);
    for (const [d, text] of TOGETHER) if (days >= d && was < d) keep(s, text, t);
    s.seen = t;
    const line = away < .5 ? '' : away < 1.5 ? 'they came back after a night away' : `they came back after ${Math.round(away)} days away`;
    return { feel: f, line };
  }

  /* A run at Zoomies. Its best is kept, and a moment when the best passes a mark
     worth telling. True when it beat a best it already had. */
  const MARKS = [100, 250, 500, 1000, 2000, 5000];
  function ran(s, m, fish = 0, t = Date.now()) {
    if (!s) return false;
    const was = s.best || 0;
    s.runs = (s.runs || 0) + 1; s.fish = (s.fish || 0) + fish;
    if (m <= was) return false;
    s.best = m;
    if (MARKS.some(v => m >= v && was < v)) keep(s, `your best run at Zoomies, ${m} m`, t);
    return was > 0;
  }

  /* What it thought by itself, when it may think: the last few, in its words. */
  function thought(s, text, t = Date.now()) {
    if (!s || !text) return;
    s.thoughts = (s.thoughts || []).concat({ t, s: String(text).slice(0, 160) }).slice(-6);
  }

  // It is being kept: its feelings now, and when.
  function save(s, feel, t = Date.now()) {
    s.seen = t;
    s.feel = Object.fromEntries(Object.entries(feel).map(([k, v]) => [k, r4(v)]));
    return s;
  }

  const date = (t, now) => {
    const d = Math.floor(now / DAY) - Math.floor(t / DAY);
    return d < 1 ? 'today' : d < 2 ? 'yesterday' : d < 7 ? `${d} days ago` : new Date(t).toLocaleDateString('en', { day: 'numeric', month: 'short' });
  };
  function temperament(s) {
    const w = [];
    for (const [k, [lo, hi]] of Object.entries(TRAITS)) {
      const v = s.traits[k];
      if (v > .72) w.push('very ' + hi); else if (v > .6) w.push(hi); else if (v < .28) w.push('very ' + lo); else if (v < .4) w.push(lo);
    }
    return w.length ? w.join(', ') : 'easygoing';
  }
  const closeness = b => b < .2 ? 'you are still getting to know them' : b < .4 ? 'you are friends' : b < .65 ? 'you are close' : 'you are very close: you love them';

  /* In words, for its brain. */
  function words(s, t = Date.now()) {
    if (!s) return '';
    const days = Math.floor((t - s.born) / DAY);
    return ['Who you are:',
      `- your name is ${s.name}; you are ${temperament(s)}`,
      `- you have lived on their screen ${days < 1 ? 'since today' : days === 1 ? 'for a day' : `for ${days} days`}; ${closeness(s.bond)}`,
      `- you remember: ${s.moments.slice(-6).map(m => `${m.s} (${date(m.t, t)})`).join('; ')}`,
      s.said.length > 1 && `- what they said to you before: ${s.said.slice(0, -1).map(q => `"${q.s}"`).join(', ')}`,
      s.thoughts?.length && `- what you thought lately: ${s.thoughts.slice(-3).map(q => `"${q.s}" (${date(q.t, t)})`).join('; ')}`,
      s.best && `- your best run at Zoomies, the game you play together: ${s.best} m, in ${s.runs} ${s.runs === 1 ? 'run' : 'runs'}`,
    ].filter(Boolean).join('\n');
  }

  return { born, felt, since, save, words, thought, ran, temperament, TRAITS };
})();
if (typeof module !== 'undefined') module.exports = Soul;
