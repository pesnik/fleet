# The pet: evidence and concept

The pet in the app (`crates/fleet-tray/src/pet.html`) comes from here.
`concept.png`, the first idea, is drawn by `render.html` (our own shader, no
third-party art) from `concept.json`.

To play with it in a browser, run `python3 -m http.server` at the top of the
repository and open `localhost:8000/design/pet/play.html`. `motion.py` draws the clips (joints posed
over time, 24 frames a second, transparent) with `render-motion.html`.

    python3 motion.py cat <folder> 288     # draw the cat's movements
    python3 motion.py ship cat <folder>    # compress them into the app

- **Acts out the work:** spells at a laptop, with headphones, or juggling. (At
  first these showed how many sessions ran, but anyone with three or more only
  ever saw juggling.) In between it has a life of its own: washes, stretches,
  chases its tail, walks, runs, leaps. Needs you: jumps and waves under a "?". Out of limit: topples and
  sees stars. Done: leaps with sparkles. Nothing to do: wanders, looks, sleeps.
- **Answers to you:** eyes follow the cursor; drag, throw, poke (four times and
  it sulks), stroke. Left at the screen's edge, it peeks in. It stays put while
  a hand is near.
- **Sessions** are small ones in swim rings that follow it: green and paddling
  (working), orange with a paw up (needs you), red and asleep (stopped).

### What we learned from MiniCPM Desk Pet and Clawd on Desk

Studied December 2026: [MiniCPM Desk Pet](https://openbmb.cn/docs/en/showcase/desk-pet)
and the project it is built on,
[Clawd on Desk](https://github.com/rullerzhou-afk/clawd-on-desk). Their charm is
acting, not rendering: a prop for every kind of work, few but large poses, quick
snaps with a hold, a big head on a small low body, and an answer to every touch.
Their code is AGPL-3.0 and the art is all rights reserved, so nothing here is
taken from either: only the ideas, with our own drawing and code.

## What the evidence says (read December 2026)

| Finding | Source | So |
|---|---|---|
| Bongo Cat, a free 2D desktop cat with hats: 96% positive of 32,830 English reviews. It reacts to every key press. | [Steam](https://store.steampowered.com/app/3419430/Bongo_Cat/) | React to real work; offer things to wear. |
| Finch, 40,294 reviews: of 400 positive ones studied, 88 mention the pet. The author credits mutual care more than the drawing. 28 reviews are about lost progress or birds. | [Appbot](https://appbot.co/blog/finch-app-reviews-emotional-attachment-user-retention-product-loyalty/) | Let people name it. Never lose or punish it. |
| Meta's Jolly: fuzzy, cream, rosy cheeks, dressable. OpenAI's Dots: accessories; looks help tell agents apart. | [Fortune](https://fortune.com/2026/10/02/meta-openai-ai-agent-mascots-jolly-dots-trust/), [NBC](https://www.nbcnews.com/tech/tech-news/meta-muse-ai-agent-response-animated-avatar-cute-rcna599736) | Soft and dressable is today's taste. |
| The same articles: critics call it marketing that makes people trust too easily. | as above | Say plainly that it is local and reads no more than Fleet does. |
| Baby-like faces are rated cuter on robots. | [Guidi, Siena](https://usiena-air.unisi.it/retrieve/7fe5ab88-dd08-4bcc-8c3e-bd831f583ecd/3757279.3785591.pdf) | Big head, low wide eyes, round cheeks. |
| Codex has built-in and custom pets. | [OpenAI](https://learn.chatgpt.com/docs/app/settings) | Let people choose and bring their own. |

Not established: that 3D is liked more than 2D (no study found; Bongo Cat is
2D), why people remove desktop pets, and the exact Codex pet file format from
its own source (GitHub was unreachable).

## What each agent's hooks can do

| Agent | Stopped at a limit | Text for the model at start |
|---|---|---|
| Claude Code | `StopFailure` | yes |
| Grok Build | `StopFailure`, type `rate_limit`; reads `.claude-plugin/` too | its guide says only `systemMessage` is read |
| Codex | not in its hook docs | `SessionStart` with `additionalContext`, once the person trusts the hook |
| OpenCode | own plugin API | own plugin API |

Sources: Grok's local guide (`09-plugins.md`, `10-hooks.md`),
[Codex plugins](https://developers.openai.com/codex/plugins/build.md),
[Codex hooks](https://learn.chatgpt.com/docs/hooks),
[OpenCode plugins](https://opencode.ai/docs/plugins).

## A brain for the pet (tried December 2026, invented data only)

| Option | Result |
|---|---|
| OpenCode's free models | Three tried (DeepSeek V4.1 Flash, Hy4 Flash, SubQ). All answered "Free usage limit reached" at once, so quality is untested. Free "for a limited time", with no published limit. |
| Apple's on-device model (macOS 26 and later) | Worked: 3 to 6 s a reply, kept character, ignored an instruction planted in a session title. Twice it stated something not in the facts, and one reply overran its context. |

[Data terms](https://opencode.ai/docs/zen) differ by free model. DeepSeek V4.1
Flash and Hy4 Flash: nothing kept, no training. Big Pickle, Tidepool, Iceman and
Flint: may be used to improve the model. NVIDIA's: no personal or confidential data.

So:

1. Fleet decides, the model only words it. What is stuck and the best step come
   from `stuck::decide`; a reply may pick a step only from that list.
2. A reply is checked against the facts. One that fails is replaced by Fleet's
   own sentence. The pet works with no model at all.
3. An adapter says whether its agent can answer a question, so any agent the
   person uses can be the brain. None is named outside its adapter.
4. Off until chosen. The person sees what is sent and where; models that keep
   or train on data are marked.
5. It thinks when spoken to or when something happens, never on a timer.
