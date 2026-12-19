# Fleet design system

<img src="brand/icon.svg" width="96" align="right" alt="Fleet app icon">

Fleet should feel like part of the operating system: a Control Center module for
your coding-agent accounts, not a web page in a window. On macOS 26 and 27 that
means Liquid Glass. On Windows 11 it means Mica. Everywhere it means system type,
system colours and the person's own settings.

The tokens live in one place, the `:root` block at the top of
[`crates/fleet-tray/src/ui.html`](../crates/fleet-tray/src/ui.html). This page
explains them; when the two disagree, the code wins and this page is wrong.

## The pet

A furry cat with a body of its own (`crates/fleet-tray/src/pet/`: its skeleton
and physics, its fur, and what it does), in one of four coats, with Fleet's
captain's cap if the person wants it. It acts out what the agents are doing, and
answers touch. It is the one part of Fleet that is there to be liked, so it moves
more than the rest and has a life of its own; with Reduce Motion it sits or lies
and stays put. Its picture must never shake: see `ARCHITECTURE.md` §10. Its bubble and numbers
use the panel's tokens. Its size follows the screen, its text doesn't
(`ARCHITECTURE.md` §10). The logo itself never changes.

## Principles

1. **Native first.** Use the platform's material, font and controls. The one
   brand colour, Fleet violet, is the accent (buttons, switches, the selected
   tab); people who want their system accent pick it in Settings.
2. **Glass is the frame, not the page.** The panel is the only glass surface,
   under a thick tint. Content sits on opaque cards. Text must read the same
   whatever window happens to be behind the panel.
3. **Colour means something.** Green, orange and red say how much room an
   account has (under 80%, 80–99%, at the limit). The accent colour marks what
   you can act on. Nothing is coloured for decoration.
4. **Honest numbers.** A reading that might be out of date looks out of date:
   a faded meter, a quieter number with `≥`, and its age. Fleet never shows an old number as if it were live.
5. **Calm.** No motion without a cause; everything respects Reduce Motion,
   Reduce Transparency and Increase Contrast.

## Brand

| | |
|---|---|
| Name | **Fleet** (working name: a rename changes the word, not the mark) |
| Mark | An **F whose middle arm is a meter**, half full: [`brand/mark.svg`](brand/mark.svg). The letter is the name; the meter is what Fleet does: how much room each account has. It is drawn with the same capsules as the meters in the app. |
| App icon | The mark in white on Fleet violet, on the macOS icon grid: [`brand/icon.svg`](brand/icon.svg). It heads the panel and the About section of Settings. |
| Fleet violet | `#8E7DFF` → `#4F3FE0` (icon); accent `#6B5BFF` light, `#9285FF` dark |

Violet sits apart from the status colours (green, orange, red), so the accent
never reads as a status. It is also clear of the colours of the agents' own
brands.

The mark never changes with usage and never takes a status colour; the
numbers next to it carry the state.

### The menu bar

The mark is the menu bar icon, drawn in code as a template image (`mark()` in
`crates/fleet-tray/src/main.rs`, on the same 24-unit grid as `mark.svg`), so
macOS tints it for light, dark and tinted menu bars. The glyph fills about
60% of the 18 pt image, like the system's own icons.

By default the icon stands alone, as the battery icon does without its
percentage. Settings can add a number: the usage of the signed-in account with
the most room (its tightest limit), shown only when it reaches 80% ("When
running low") or always.

## Tokens

### Type

| Token | Value | Use |
|---|---|---|
| `--font` | SF Pro (`-apple-system`), Segoe UI Variable, `system-ui` | everything |
| `--font-num` | SF Pro Rounded (`ui-rounded`) | percentages and counts, with tabular figures |

| Style | Size / line | Weight | Use |
|---|---|---|---|
| Title | 15 / 18 | 650 | the panel name |
| Headline | 13 / 16 | 600 | card titles, account names |
| Body | 13 / 16 | 400 | text |
| Callout | 12 / 15 | 500 | buttons |
| Caption | 11 / 14 | 400 | secondary lines, section labels |
| Caption 2 | 10.5 / 13 | 400–500 | reset times, chips |
| Number | 13–19 | 600 rounded | meters and stats |

Section labels are sentence case, not upper case, as in macOS 26.

### Space

A 4 px grid: `--s1` 4, `--s2` 8, `--s3` 12, `--s4` 16. Cards are 8 apart and
have 12 inside.

### Radius

Corners are concentric: an inner corner is the outer corner minus the gap
between them.

| Token | Value | Use |
|---|---|---|
| `--r-panel` | 20 | the panel window (`RADIUS` in `main.rs`) |
| `--r-card` | 12 | cards, callouts, stats (20 − 8 inset) |
| `--r-inner` | 8 | notes inside cards, text fields |
| `--r-cap` | capsule | every control: buttons, tabs, chips, meters |

### Colour

Colours are named for their job, in layers from back to front. Components use
the names only; the values are in the token block, once for light and once for
dark.

| Layer | Token | Meaning |
|---|---|---|
| Panel | `--surface` | the panel background, where there is no material |
| | `--surface-glass` | the same colour as a thick tint over a material |
| Content | `--card` | cards: opaque, and never darker than the panel in dark mode |
| | `--thumb` | the selected segment |
| Controls | `--fill`, `--fill-2` | buttons, chips, meter tracks; hover |
| | `--accent-fill`, `--on-accent` | prominent buttons and switches; text on them |
| Text | `--label`, `--label-2` | primary, secondary |
| | `--bad-text` | errors and destructive actions, on cards and the panel |
| | `--on-warn` | text on an orange badge |
| Shapes only | `--accent` | chart bars, focus ring, callout tint |
| | `--ok`, `--warn`, `--bad` | room left: under 80%, 80–99%, at the limit |
| | `--label-3`, `--separator` | idle dots; hairlines |

"System" in Settings replaces both accents with the person's own
(`-apple-system-control-accent`). Its contrast is then the system's.

**The rule:** every text colour has at least 4.5:1 on everything it sits on (the
minimum in Apple's guidelines and WCAG AA), in light, dark and Increase
Contrast, over the darkest and the brightest window. The test
`text_is_legible_in_every_environment` computes it from the tokens, so a colour
that breaks it fails CI. `components_use_tokens_not_colours` keeps stray colours
out of the components.

### Materials

`apply_material()` in `main.rs` puts the platform's material behind the page
and tells the page which one it got (`html[data-material]`):

| Platform | Material | Page |
|---|---|---|
| macOS 26+ | Liquid Glass (`NSGlassEffectView`, Regular), radius 20 | `--surface-glass` |
| macOS 10.14–15 | Vibrancy (`NSVisualEffectView`, Popover) | `--surface-glass` |
| Windows 11 | Mica, else Acrylic | `--surface-glass` |
| Linux, older Windows | none | paints `--surface` |

Liquid Glass follows the person's Clear / Tinted setting (macOS 27) and Reduce
Transparency by itself.

**Why the tint.** A material takes on the brightness of what is behind it. In
dark mode over a white window, macOS 27 renders it as a mid-grey: 158 of 255 for
regular glass, 216 for clear, 145 for a popover. Native labels adapt to that
(vibrancy). Text in a web view doesn't, so the panel brings its own tint of
`--surface`, thick enough for the rule above.

## Components

- **Toolbar.** Mark, title, subtitle, then capsules on the right: icon buttons
  are 26 px circles, text buttons are capsules.
- **Tabs.** A segmented control with a raised thumb, the full width of the panel.
  A badge on a tab counts things that need you (waiting sessions, new folders).
- **Card.** `--card` on `--r-card`, a hairline shadow, no border.
- **Meter.** Label, a 6 px capsule track, the percentage in rounded figures,
  and a line under it with the reset time and how old the reading is.
- **Callout.** A card tinted by meaning: accent for suggestions, green for "use
  next", orange notes for things to check.
- **Buttons.** Plain (fill), prominent (accent, one per view at most) and
  borderless (for secondary actions in a row).
- **Settings.** Grouped rows as in System Settings: a group is a card, a row
  is a title, an optional line under it, and one control on the right
  (a switch, a pop-up, a segmented control or a small button). Every setting
  takes effect at once; there is no Save.
- **Icons.** SF Symbols style: 1.6 px strokes on a 16 px grid, round ends. Add
  them to `I` in `ui.html`.

## Accessibility

- Text contrast is at least 4.5:1, checked by a test (see Colour). Increase
  Contrast makes the panel opaque, secondary text primary, and hairlines 1 px
  borders.
- Every icon-only button has a `title` and an `aria-label`.
- Focus is shown with a 3 px accent ring on keyboard focus only.
- Reduce Motion turns transitions off.
- Status is never colour alone: meters carry the number, sessions carry a word.

## Checking a change

`FLEET_TRAY_OPEN=accounts FLEET_TRAY_THEME=light fleet-tray` opens the panel on
a tab, in one appearance, and keeps it open. Look at light and dark, each over a
white and a black window.
