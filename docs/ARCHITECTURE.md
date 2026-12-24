# Fleet: system design

**Status: draft for review, 19 December 2026. Nothing here is built unless it
says so.** Once agreed, this replaces the architecture and roadmap sections of
[`RESEARCH.md`](RESEARCH.md) (§8, §13) and the build spec in
[`BUILD.md`](BUILD.md). The look of things is in [`design.md`](design.md).

## 1. What Fleet is for

**Fleet keeps your coding agents' work moving.** It notices when work is stuck
(stopped at a limit, waiting for you, gone quiet), says what the best next step
is and why, and does it when you say so.

Until now Fleet was built around accounts: how much is left in each. That stays,
but in a supporting role. People don't care that an account is at 100%; they care
that two sessions stopped and something else could carry on.

### Where it stops

Fleet does not:

- plan or split up tasks (that is an orchestrator's job; Fleet gives it facts);
- pass model traffic through itself, or change the agents' programs;
- hold, copy or swap logins;
- share or pool accounts between people.

### Principles

1. **Work first.** Every screen answers "what needs me?" before "how much is
   left?".
2. **One brain, many faces.** Deciding happens in one place. The commands, panel,
   pet and agents show the same suggestions in the same words.
3. **Say why, or say "can't tell".** Every suggestion carries its reason. A guess
   is never shown as a fact.
4. **Nothing is lost.** A move leaves the original conversation as it was. Every
   action has a preview.
5. **You decide.** Fleet proposes. What it may do alone is short, listed, and off
   until you turn it on (§5).
6. **Works with no model and no network.** Rules and local files are enough for
   everything essential.

## 2. Words

| Word | Meaning |
|---|---|
| **Account** | Who pays: a login with a provider, in one organization. Has limits |
| **Folder** | Where an agent keeps a login and its history (`~/.claude-work`). Its account can change |
| **Session** | One conversation with one agent |
| **Thread** | A piece of work: a session and the sessions that continued it, in any account or agent |
| **Suggestion** | A stuck session, the best next step, why, and the alternatives |
| **Rule** | Something you told Fleet to always respect ("keep work for nightly jobs") |

A name always means the account shown under it; a folder goes by its real name
(already built). "Home", the old word for folder, goes away.

**Thread is the new idea.** Today a fresh start in another account is a new,
unrelated session. With threads, "the upload fix" stays one row with one history,
wherever it runs. People rarely need the word itself: lists show one line per
piece of work.

## 3. The loop

```
 agents' files ──▶ SEE ──▶ DECIDE ──▶ DO ──▶ REMEMBER
 agents' own       │        (rules)    │        │
 commands ─────────┘           ▲       │        │
                               └───────┴────────┘
```

| Step | What it does | Where |
|---|---|---|
| **See** | Adapters report folders, logins, limits, sessions, requests | `fleet-<agent>` crates |
| **Decide** | A pure function: current state + rules → suggestions | `fleet-core` |
| **Do** | Every action goes through one path: preview, check, run, record | `fleet-core` |
| **Remember** | What was suggested, chosen and done, and how it went | local database |

Deciding is a pure function on purpose: the same state always gives the same
suggestion, so it can be tested with plain data and explained afterwards.

## 4. What counts as stuck

First version of the rules. The numbers are starting points, to be adjusted once
Fleet remembers outcomes.

| Situation | How Fleet knows | Best step |
|---|---|---|
| Stopped at a limit, resets within 30 min | Session state, reset time | Wait |
| Stopped at a limit, resets later, another account may take it | … and `pick` | Move |
| Stopped, and no account of that agent has room | … | Hand over to another agent, or wait |
| Close to a limit while working | Limit reading, later the forecast | Wrap up, or move at a natural pause |
| Waiting for you | Session state | Take you to its window |
| Quiet for long while "working" | Last change to its log | Look at it |
| Its account has room again | Limit reset passed | Resume it there |

How to move also follows from facts:

- **More than about 150k tokens of context:** start fresh with a brief. The new
  account would otherwise read all of it uncached.
- **The old session is still open:** start fresh, or ask to close it first. Two
  programs must not write one conversation.
- **Another organization:** what matters is whether somebody else can look in
  there, not that it is another one. Fleet knows from the plan where the provider
  sells it to individuals, and otherwise asks the person once per organization
  (`yours`). Only when others can, or nobody has said, does it warn before
  anything is copied. Agents take Fleet's word for it instead of asking again. The
  move itself is still the person's to ask for (§5).

`fleet pick` stays, as the part that ranks accounts. It answers "where should new
work start?"; suggestions answer "what should happen to this work?".

## 5. Who may do what

Providers' terms set the outer limit. This is our reading, not legal advice.

| Provider | What the terms say | Read |
|---|---|---|
| Anthropic | [Usage policy](https://www.anthropic.com/legal/aup): no "services that route requests through consumer subscriptions". [Claude Code legal page](https://code.claude.com/docs/en/legal-and-compliance): plan limits "assume ordinary, individual usage"; products should use an API key; signing in to the unmodified program with your own subscription is fine. [Consumer terms](https://www.anthropic.com/legal/consumer-terms): no sharing of logins | 19 Dec 2026 |
| OpenAI | [Terms of use](https://openai.com/policies/row-terms-of-use/): users may not "circumvent any rate limits or restrictions"; no sharing of logins | 19 Dec 2026 |
| xAI | Not read: the page refused us | open |

None of the pages we read says whether one person may hold several accounts for
ordinary use. Anthropic forbids it for evading bans and guardrails. So:

| Action | Policy |
|---|---|
| Show limits, sessions, usage, suggestions | Always |
| Take you to a window | On your click |
| Resume in the **same** account after its reset | On your click; may be automatic if you turn it on |
| Hand over to a **different provider** you use | On your click |
| Move to another **Anthropic** account | On your click, every time. Never automatic |
| Move to another **OpenAI** account because of a limit | Not suggested. Fleet offers waiting or another provider |
| Sign in, sign out, switch a folder's account | Only by you, in the agent's own login |

This is stricter than today: `fleet pick --agent codex` currently ranks several
Codex accounts by room. Choosing an account before starting work stays; offering
one as the way past a limit goes.

Work and personal accounts are the case Fleet supports best, and its wording
should say so. It must never advertise "unlimited" use.

## 6. Parts

### One loop, no separate daemon

Quick reactions need something that is always running. Rather than add a daemon,
the loop is a library that one process runs at a time (a lock file decides):

- the **menu bar app**, if it is open;
- otherwise **`fleet watch`**, for servers and orchestrators;
- otherwise nothing: each command does one pass itself, as today.

It watches the agents' log files for changes, so session states update in
seconds. Limits are still read on a schedule, through the agents' own commands.

**The local database is the meeting point.** Clients read it; only the loop and
actions write it. There is no server to secure or version.

### Database

| Table | Holds | Change from today |
|---|---|---|
| `accounts` | Names, rules of use | joins `labels` and `account_policies` |
| `folders`, `logins` | Folders and who was signed in when | renamed, carried over |
| `requests` | Tokens per request, credited to an account | as now |
| `forecasts` | What was predicted, and what happened | **new** |
| `limits` | Each reading that changed (the forecast needs the history) | was in the event log |
| `sessions` | One row per session: state, context size, `thread_id`, `continued_from` | **new**; was a snapshot in JSON |
| `session_states` | When each session entered and left a state (§11) | **new** |
| `suggestions` | Situation, step, reason, alternatives; open, taken, dismissed or out of date | **new** |
| `actions` | What was run, its preview and result | **new** |
| `rules` | Your standing rules | **new** |

The general event log goes away. `requests` and `sessions` can be rebuilt from
the agents' own files; `logins`, names, rules, suggestions and actions cannot, so
upgrades must always carry those over.

### What an adapter promises

The contract keeps today's calls and gains two things:

- **`abilities()`**: what this agent lets Fleet know and do. The interface shows
  gaps as gaps.
- **`start(folder, brief)`**: begin a session from a brief. This makes handing
  over between agents possible, since a brief is only text.

What each can do today, except the last row, which is new:

| | Claude Code | Codex | Grok | OpenCode |
|---|---|---|---|---|
| Limits | yes | yes | monthly | none |
| Working / idle | yes | from its log | yes | recent only |
| Waiting for you | yes | no | no | no |
| Continue in another folder | yes | fresh only | not yet | not yet |
| Start from a brief | yes | to test | to test | to test |

A new session has to be tied to its thread. Claude Code accepts a session id
chosen in advance (`--session-id`); for the others, the brief carries a short
reference that Fleet finds in the new log.

### How agents learn about Fleet

Each adapter says how its agent learns, and setup treats them all alike:
`skills_dir()` names the folder it reads a person's
[Agent Skills](https://agentskills.io) from, and `plugins()` offers more where the
agent has a plugin system. Agents that name the same folder share one copy. The
skill mentions no agent by name: it tells the reader to ask Fleet which ones are
here. A new adapter therefore gets all of this by answering one question.

## 7. Commands

Ten, down from fifteen. Running `fleet` alone shows what needs you, then accounts.

| Command | Does | Replaces |
|---|---|---|
| `fleet stuck` | What needs a step, the best one, and why | new |
| `fleet sessions` | Work, running or recent | `sessions` |
| `fleet run [account]` | Start an agent. Without an account: suggests one | `run` |
| `fleet move <session> [--to account or agent]` | Move or hand over. Without `--to`: suggests | `continue` |
| `fleet accounts` | Accounts, limits, folders; `add`, `name`, `login`, `rule`, `follow` | `status`, `account`, `accounts`, `homes` |
| `fleet pick` | Accounts ranked by room | `pick` |
| `fleet usage` | Tokens by account, project, model, day | `usage` |
| `fleet watch` | Changes as they happen; runs the loop | `watch`, `sync` |
| `fleet setup` | Connect agents, start at login, undo | `setup`, `autostart` |
| `fleet mcp` | The same reads for agents without a shell | `mcp` |

Conventions: reads take `--json`; actions take `--plan` (show, don't do); output
goes to stdout and problems to stderr; nothing waits for a yes without a terminal;
JSON carries a `schema` number from the first release.

The local HTTP API (`fleet serve`) goes. Nobody is known to use it, commands and
MCP cover the same reads, and an open port is one more thing to defend.

## 8. Faces

- **Panel.** Opens on "Needs you": suggestions with buttons, then accounts.
- **Pet.** The top suggestion, always in sight (§10).
- **Agents.** The skill and hooks use `fleet stuck --json` and `fleet move --plan`.

## 9. The forecast

**It answers "how much work still fits?", not "what time will I run out?".**

We tried it on real readings before designing it: five weekly windows in use on
one busy machine over one day, so treat the figures as a first hint.

| Predicting a weekly limit | 1 h ahead | 3 h | 6 h |
|---|---|---|---|
| Assume nothing more is used | 1.0 | 3.1 | 6.1 |
| Extend the last hour's pace | 1.1 | 3.7 | 6.1 |
| Extend the last 24 hours' pace | 1.1 | 2.9 | 3.9 |
| If we knew how much would be used | 0.2 | 0.5 | 0.9 |

*(average error, in percentage points)*

- **The limit side is predictable.** Weighted tokens (output and cache writes
  count more, cache reads less) explain the percentage closely, and accounts on
  the same plan cost about the same per 1%. The last row used a cost fitted on the
  same day, so the true error will be larger.
- **The human side isn't.** A short burst says little about the next hours. The
  obvious "at this pace you run out at 6 pm" was no better than no forecast.

So Fleet will:

1. **Learn the cost of 1%** per plan and window from its own readings, and keep
   checking it. A sudden change means the provider changed the plan, or the
   account is used on another machine Fleet can't see.
2. **Say what fits, in familiar units:** "room for about 3 more sessions like
   today's", "this one fits; the migration probably doesn't".
3. **Use it before work starts.** The best moment to avoid a stop is when choosing
   the account, so `run` and `pick` use it first.
4. **Give a range, or nothing.** With less than a day of history it says "can't
   tell yet". Every forecast is stored and compared with what happened; the
   accuracy is shown in Settings.

It also covers the opposite case: allowance that will expire unused. "work
resets tonight with 30% left" is a good moment for work that was waiting.

This is arithmetic over local data. It needs no model.

## 10. The pet

**What it is for:** many agents run out of sight, and you need to know one thing:
does anything need me? A notification interrupts and then is gone. A list must be
opened. The pet sits in the corner of your eye, and stays honest until it's dealt
with.

### What it shows

One mood for everything, the most urgent first:

| Mood | When | What it does |
|---|---|---|
| **Needs you** | A question or permission is waiting | Raises a paw and meows, with a question mark; the bubble names the work. Unanswered, it stands up and paws at the screen after 3, 10 and 30 minutes, then leaves it to its number |
| **Stopped** | Work hit a limit, or went quiet | Yawns, a long low call, and flops over; the bubble has the way out |
| **Running low** | Running work probably won't fit | Paces, ears back; suggests a hand-over point |
| **Can go on** | The limit that stopped it is over | Stretches, then hops |
| **Seen to** | You answered | A slow blink, and a heart |
| **Working** | Agents are busy and fine | Spells of typing, music or juggling, with breaks |
| **Done** | Something finished | Hops, with stars |
| **Resting** | Nothing running | Only breaks, and naps |

Beside it sits one small copy of it per running piece of work (at most five, then
a number), in a ring that is green when it works, orange when it waits for you
and red when it stopped. So 20 sessions don't become 20 pets. They follow it, and
can be hidden.

### What it says

One bubble at a time, with the reason and at most three choices. It opens when
there is something new, folds after 15 seconds, and leaves a number on the pet
until the matter is settled:

> **The upload fix stopped.** client is full for 2 days. personal has room, in another
> organization.
> **[Move to personal]  [Wait]  [More…]**

> **Good morning.** Two pieces of work finished overnight, and one has a question.
> **[Show me]**

Dismissing a suggestion is remembered, and it doesn't come back unless the facts
change. Repeated dismissals offer a rule: "Stop suggesting personal for this project?"

### How it behaves

- It has a life of its own, from a few needs that rise and fall (rest, play,
  grooming, curiosity, company): it sits and watches, washes with a paw, scratches
  an ear, stretches, loafs, naps curled up, rolls on its side, chases its tail,
  plays with a ball of yarn, walks, trots and jumps onto the tops of windows. Free
  to roam, it uses the bottom of the screen and the windows on it; otherwise it
  stays where it is and does the rest on the spot. It sits still while you are
  near it or its bubble is open, and naps when nobody has touched the mouse for two
  minutes. The charm is the point, but it never hides news: what happens to your
  work comes first.
- It notices what is around it: a window that opens or comes to the front (it
  turns to look), that you type (it types along with you, and stays out of the
  way), the time of day (sleepier at night), a computer saving its battery
  (calmer). It knows only where windows are and which app they belong to: never
  titles, what they show, or which keys you press.
- It remembers what happened lately (you stroked it, threw it, it jumped onto the
  Ghostty window) and tells its brain where it is and what it did, so it can talk
  about it (§12).
- Click the pet: what it has to say, or a summary. Click a button: the action,
  with its preview.
- It answers touch: stroke it and it purrs, poke it and it turns to you, pull its
  tail or poke it too often and it puffs up, arches and turns its back; pick it up
  by the scruff and it dangles, throw it and it turns in the air and lands on its
  feet (dizzy, if shaken).
- Only the pet and its bubble take the mouse. Clicks around them go to what is
  behind.
- Each new matter gets its own reaction, also when an older one is still open.
  When you come back to the computer it greets you, then tells what waits.
- Click a kitten: it hops, and the bubble tells about its piece of work.
- **Its voice** (`pet/voice.js`) is off until you choose it: "Needs you"
  (a question, a stop, little left, can go on) or "Chatty" (also greetings,
  purring, hissing, and something finished). The sounds are recordings of real
  cats in the public domain (`pet/sounds/README.md`), at a pitch of its own for
  every cat, and come from its side of the screen. It is silent in a quiet hour
  and, on a Mac, while a microphone is in use: Fleet asks the system whether one
  is on and never listens. The sound device is let go after each sound.
- It takes the keyboard only while you type to it or play a game with it, and
  never covers a full-screen app. It follows Focus modes and Reduce Motion, and
  has "Quiet for an hour".
- While the pet is on, Fleet's notifications are off: one voice, not two.
- Off by default. Offered once, after Fleet has first helped with a stopped
  session, when its use is clear.

### Its soul

It is the same cat every day (`pet/soul.js`). It is born once with a name and a
temperament of its own: bold or shy, playful or calm, lazy or busy, cuddly or
aloof, curious or steady, so no two are alike. The temperament leans what it
chooses to do and how its needs rise (a lazy one naps more, a bold one climbs
and jumps more). It grows with how it is treated: stroked, played with and talked
to, it comes closer; pulled by the tail, thrown or shaken, it grows warier, and
its temperament drifts a little the same way. It keeps a few moments for good
(the first time you stroked it, a hundred talks, a month together), and the last
few things you said to it. Its mood carries over a restart: back after a night
it is rested and wants to play; a long time apart cools the bond a little. The
closer it is, the gladder it is when you come back.

Its brain reads it in words each time you talk to it, before everything else, and
is told to be that cat and never to make up a memory. It is kept in
`pet-soul.json` in Fleet's data folder, on this computer only; deleting the file
starts a new cat.

### Its will

Without a brain it lives by habits: about thirty deeds, chosen by its needs and
temperament with some chance. With a brain, and "Thinks for itself" on in
Settings (off by default), it also decides for itself (`fleet-brain/src/will.rs`).
It works the way an animal does, in three layers:

- **Reflexes** stay in the page and run every frame: balance, footing, flinching
  when poked, eyes on the pointer. A model takes seconds; a body can't wait.
- **Skills** are words the body knows: go somewhere (walk, trot, creep, run),
  jump onto a place, look at something, take a posture, pat or pounce, show a
  mood, wait, or do one of its deeds (wash, nap, play, type…). The body carries
  each out with its own physics, and finds its way up to a high window one jump
  at a time, from the end nearest it.
- **Will**: now and then (every few minutes while the person is there, sooner
  after something happens: they come back, stroke it, a new window opens) the
  page sends its soul, its senses, and the places it can reach, by name: the
  bottom of the screen, the tops of windows, named by app, and whatever has come
  onto the screen (below). The model answers
  with one thought and up to 8 moves. A move that isn't one of the words, or goes
  to a place that wasn't listed, is dropped. Nothing it writes is ever run.

Its thoughts are kept in its soul (the last 6), so it can tell later why it did
something. Anything that happens to its body, a hand, a fall, the person
leaving, breaks a plan off as it would a deed; the pointer passing by does not.
The app holds it to 24 thoughts an hour and 45 s between two, whatever the page
asks, so a brain that costs money never costs much; nothing is asked while the
person is away. It sends what a conversation sends, without the question:
its soul, where it is, the names of open apps, never window titles.

### The world

Things come onto the screen by themselves, stay a while and go again. Nobody
asks for them, not even its brain: the first after two to four minutes of the
person's presence, then one every four to ten, one at a time. None comes while it
sleeps, plays a game or isn't free to roam, while they talk or type, on a low
battery, or when the system asks for less motion, and none just after a game.
Which comes depends on the hour and on what came last. What it does with them
comes from its temperament, needs and bond, like everything else: a bold or
playful cat goes at once, a shy one watches first, a lazy one may not bother.
While one is there it is in what the cat senses, and a place its will can name.

- **Steps** come out of the wall one after another, oak shelves on iron
  brackets, and fold away again. It climbs them with the same jumps as onto
  windows. A step never folds under a paw or below where it is, so it can always
  come down.
- **A cardboard box** drops onto the bottom of the screen, and its flaps spring
  open. It goes in over the front, looks out over the rim, loafs or naps in it,
  and jumps out again. The box doesn't leave with it inside.
- **A butterfly** by day, **a moth** in the evening, wanders about near it and
  lands on its head or on a window. It watches, paws and leaps at it; after a
  few close calls the butterfly flies off.
- **A patch of sun**, by day, falls across the floor with dust in it. It lies down
  in it, and its fur warms in the light.
- **A wind-up mouse** zips about, stops, and runs down. It stalks it, pounces,
  and bats it so that it tumbles.
- **A little bird**, by day, lands on a window or the floor, hops, pecks and
  sings. It crouches and chatters at it. If it comes too close the bird flies to
  another perch, and the second time it flies away.

Each is a kind in `pet/alive.js` ("The world", `GUESTS`). A kind says when it
may come, how it comes and goes, what the cat senses of it and calls it, the
places it adds, which deed it pulls towards and how hard, its parts in 3D, and
its light and shadows. A new kind is one more entry. The first time with each is
a moment its soul keeps.

**How it is drawn.** The world has a picture of its own behind the animal's
(`#world`; `Fur.scene` in `pet/fur.js`). It is only as large as what is out, and
it is only redrawn while something moves. One set of rules keeps what comes on
the screen of a piece with the cat:

- **Scale.** One unit is the cat's shoulder height, about 25 cm. Everything is
  its real size against that: a box is 45 by 32 cm and 22 cm high.
- **Materials.** A few real ones, made of the same light as the cat: oak with
  grain and a felt pad, black iron, kraft board with a paler cut edge, felt,
  brass, feathers. There are no outlines and no flat cards.
- **Light.** The cat's own lamp, from above and in front. Shadows are soft blots
  on the floor and on the wall behind, and a patch of sun warms what lies in it.
- **Depth.** Both pictures share one camera that looks down a little, so what is
  further back stands higher. The box stands behind the line the cat walks
  along: it passes in front of the box, goes in over its front wall, and the wall
  hides what is inside. In the box, its walls hold the body, tail and all.
- **Motion.** What comes and goes moves. It springs out a little too far and
  back (`pop`), or falls with the cat's own gravity. Only light fades. Each
  spring is worked out from the time since it started, so it looks the same at
  two frames a second as at 120.

### Zoomies

A running game, and the one thing that waits to be asked. Start it from its menu
(**Play Zoomies**), or by asking for it: it can be the movement a reply comes
with (§12). The cat itself runs, with its physics, through a land of its own that
goes by: hills at two distances, grass and flowers, and a day that passes as it
runs, through dusk to a night with stars and a moon, and morning again. Space, ↑ or a click jumps, higher while held; ↓ ducks, or in the air
comes down faster; P pauses and Esc stops. In its way are a cucumber or two, a
cardboard box it can also land on, two boxes stacked, a robot vacuum coming at
it, and birds flying low, at head height (duck) or high (run under). There are
fish to catch. It goes from a trot to a gallop, and running into something is a
real tumble.

**Points.** It scores 10 a metre, 25 for each thing it gets past (40 for a
stack), 30 for landing on a box and 50 for a fish. At every thousand it trills
and the count pulses. Its best is kept in its soul, so its brain knows it, and
passing 1,000, 2,500, 5,000 points and so on is a moment it remembers. While the
game is out the pet has the keyboard. Esc or Done gives it back, and a click on
another app pauses the game.

### What it looks like

Its own character, not another company's mascot: a kitten-proportioned cat, in
calico, ginger, grey, black or Persian (`COAT` in `pet/fur.js`: a colour for every
place on the body, and optionally a form: how long and fine the fur is, the shape
of the face, the ears and the tail; so more can be added without code). Fleet's captain's cap is a choice,
off by default. Each running piece of work is a kitten beside it (at most five,
then a number), with a collar that is green when it works, orange when it waits
for you (it waves) and red when it stopped (it sleeps). The kittens have bodies
too: they follow it, and jump up after it.

### How big it is

Fitted to the screen it's on: 10% of the usable height, between 72 and 120
points, so that its face can be read. Moving it to another screen refits it. Only
the character scales; the bubble's text keeps the system's reading size, because
text should not shrink on a small laptop. Settings offers a step smaller or larger.

### How it's built

Nothing is recorded: it has a body.

- **Skeleton and physics** (`pet/body.js`): 28 weighted points (spine, head, four
  legs, tail) in a world with gravity. Each moment it works out how it means to
  hold itself (a posture, steps of a real gait: walk, trot; gallop exists but isn't
  used), and muscles pull the body towards that by shape matching (Müller et al.
  2005). They cannot lift it: it moves because its paws push on the ground, falls
  when they don't, and rights itself in the air.
- **Fur** (`pet/fur.js`): one skin made at start from rounded shapes on the bones,
  bent by them on the graphics chip, drawn 16 times further out with thinner hairs
  (shell fur, Lengyel et al. 2001), combed along the body. WebGL 2. The system may
  take the drawing away (after sleep, a change of graphics card, or for memory);
  the page asks for it back and builds the skin again, and reloads if it is not
  given back within 5 s. Without that the animal vanished and left only its badge.
  Whatever goes wrong in one frame, the next still comes: the error is sent to
  the app's log once, and a body whose numbers came apart is stood up again where
  it last stood.
- **Behaviour** (`pet/alive.js`): small programs that say what they want (go
  there, sit, put this paw there, look at that). Any can be broken off; the next
  starts from wherever the body is. A key going down counts as the person being there, as
  much as the mouse moving: someone typing in a terminal is not away, and the
  animal walks, plays and climbs then instead of lying down to sleep.
- **Its window covers the screen and never moves.** The page moves the picture
  inside it in the same frame as it draws it. (A window that follows the animal
  always arrives a moment late, and the picture shakes: people felt sick.) The
  drawn body is the simulated one with the jolts of each footfall smoothed out,
  most at the head; planted paws are not smoothed, so they don't slide.
- It draws in step with the display: every frame while something moves, every
  other one at rest, 15 a second asleep, two when nobody is there.

Not yet measured on the new body: what it costs (the old drawings took 7 to 8% of
one core and about 320 MB for the whole app).

## 11. Productivity

**Measure the work that didn't happen, not the person.** Agents make it easy to
count tokens and lines, which say little. What people lose is time: work that
stood still while something could have been done about it.

On the same machine, over one day, open Claude Code sessions spent about **51
session-hours stopped at a limit, 31 working, and 4 waiting for an answer** (more
were open but idle). Some of the stopped ones may have been abandoned, so this is
an upper bound. It still shows where to look first.

| Question | Measure | What Fleet can do |
|---|---|---|
| What stood still? | Hours stopped at a limit while another allowed option had room | Suggest the step sooner |
| What waited for me? | Time from "needs you" or "done" to your next reply | The pet; order by waiting time |
| What went to waste? | Allowance left at a reset; tokens spent re-reading after moves | Say what fits; suggest a brief |
| What came out of it? | Commits made on the branch while the work ran | Show them beside the work |
| Where did it go? | Use by project, branch and model | `fleet usage` (exists) |

### Where it shows

- **The recap**, once a day and once a week: what finished, what's open, what
  stood still and why, and one thing that would have helped. In the panel, from
  the pet in the morning, and as `fleet usage --recap`, ready for a stand-up.
- **The day ahead:** how much room each account has until its reset, and what is
  waiting to be picked up.
- **Beside each piece of work:** time working, time stopped, accounts used,
  commits.

### What it won't do

- No score, ranking or streaks, and no "lines of code".
- No comparing people, and nothing leaves the machine. A manager can't use Fleet
  to watch a team.
- No claim that Fleet caused a result. Commits are listed as "made while this
  ran".

## 12. The brain

Off until you add one (`fleet brain add`). With a model of your choice you can ask
Fleet things in your own words: `fleet ask`, or type to the pet. Everything else
works without it.

**One kind of provider: an address, a model and a key.** Servers (vLLM, SGLang),
gateways (LiteLLM), services (OpenRouter) and programs on this computer (Ollama,
llama.cpp, LM Studio) all speak the OpenAI protocol. The well-known ones are rows
in a table, not code. They differ in how to switch off long thinking and how
strictly they can hold a reply to a form; Fleet finds that out with made-up facts.

**Nobody has to know models.** Say where; sign in in the browser where a service
has that, or give a key. Fleet then tries a few models side by side with made-up
facts: the most used ones that cost cents and can keep to a form, one per maker.
It proposes the one that points at the right step, makes nothing up, and is fastest,
with its price and what it will get to see. *Other models* lists the rest. Settings
and `fleet brain add` go through the same steps (`brain_add.rs`). A sign-in is kept
as soon as it works, so a busy model never means starting over.

**Fleet decides, the model words it** (`crates/fleet-brain`). With each question it
gets short facts and the steps Fleet would offer anyway. It returns a sentence, one
of those steps at most, and a movement for the pet.

- The step becomes a button. Nothing the model writes is ever run.
- A number that isn't in the facts sends the reply back once; after that Fleet
  speaks in its own words.
- What is sent, where, and who can read it: the model only recognizes that kind of
  question. Fleet answers it, since a wrong answer there is a broken promise.
- Never sent: emails, keys, paths, code, conversations with agents. Titles are other
  programs' text and are marked as such.
- The conversation is kept in memory for ten minutes, not saved.
- It answers when spoken to, never on a timer.
- Keys: the macOS Keychain, elsewhere a file only you can read; or a variable or
  command you name. A key goes to the address you gave and follows no redirect.

Next: words for events (work finished, work stopped), and an agent you already use
as the brain, where its terms allow.

**Not offered: running Fleet's own chat in the background on a Claude
subscription.** Anthropic's legal page tells products to use an API key. Opening
Claude Code for you to use is different from Fleet using your plan as its engine.

## 13. What we give up

| Give up | Cost to us |
|---|---|
| "No background process" | Battery and memory to watch; must stay near zero when idle |
| HTTP API | Someone may ask for it back |
| Fully automatic switching at a limit | Some tools will offer it; we won't |
| "Never makes a model call" | Becomes "off unless you turn it on" |
| Equal treatment of agents | Claude Code is ahead; the gaps are visible |
| The pet on every system at first | Linux and Windows get the panel |
| Today's command names, JSON and database | Free now; expensive after the first release |

What stays: adapters and their read limits, the credential safeguards, crediting
requests to accounts, names, the design system.

## 14. Risks

1. **Provider terms change**, or we read them wrong. Keep §5 dated, and check it
   before each release.
2. **Agents change their files.** Say "can't tell", test against saved samples,
   and fix adapters separately from the rest.
3. **A wrong move costs more than a wrong number.** Preview, keep the original,
   record the action.
4. **Too many suggestions.** One per thread, and one at a time in the pet. If most
   are dismissed, the rule behind them is wrong.
5. **Growing into an orchestrator.** Check new ideas against §1.

## 15. Order

Each step is useful alone and can be released.

| Step | Contents | Done when |
|---|---|---|
| 1. Shape | Words, commands, JSON, database with carry-over | Old data opens; docs match |
| 2. Work | Sessions and threads, `stuck`, `move`, "Needs you" in the panel; time in each state is recorded from here on | A session stopped at a limit is moved in one click and stays one row |
| 3. Alive | The loop with file watching, and the pet | A change shows within 2 seconds; idle cost is negligible; the test in §10 |
| 4. Ahead | What still fits, in `run`, `pick` and suggestions | Beats "nothing changes" on stored forecasts |
| 5. Recap | Time stopped and waiting, the daily and weekly recap | People read it twice |
| 6. Words | Chat and standing rules | Useful with the model off |

The code on GitHub is behind what is built, so the waiting commits should be
pushed before step 1 starts.

## 16. To decide

1. **The purpose in §1.** Everything else follows from it.
2. **The stricter rules in §5**, above all not suggesting another OpenAI account
   at a limit, and never moving automatically between accounts of one provider.
3. **Dropping the HTTP API.**

Decided: the pet is a furry animal, not the mark come alive (19 December 2026).
Decided: the name stays **Fleet** (19 December 2026).

## 17. Not known yet

- How to bring the right terminal window or pane forward (Terminal, iTerm, tmux
  and others all differ), and how to open new work next to the old.
- Whether Codex, Grok and OpenCode start cleanly from a long brief.
- How background use of `claude -p` counts against plans. Reports disagree and we
  found no official page.
- xAI's terms.
