# Fleet design system

<img src="brand/icon.svg" width="96" align="right" alt="Fleet app icon">

Fleet should feel like part of the operating system: a Control Center module for
your coding-agent accounts, not a web page in a window. On macOS 26 and 27 that
means Liquid Glass. On Windows 11 it means Mica. Everywhere it means system type,
system colours and the person's own settings.

The tokens live in one place, the `:root` block at the top of
[`crates/fleet-tray/src/ui.html`](../crates/fleet-tray/src/ui.html). This page
explains them; when the two disagree, the code wins and this page is wrong.

## Principles

1. **Native first.** Use the platform's material, font and controls. The one
   brand colour, Fleet violet, is the accent (buttons, switches, the selected
   tab); people who want their system accent pick it in Settings.
2. **Content on glass, never glass on glass.** The panel is the only glass
   surface. Everything on it sits on cards: a light veil that keeps text legible
   when the person sets Liquid Glass to Clear.
3. **Colour means something.** Green, orange and red say how much room an
   account has (under 80%, 80–99%, at the limit). The accent colour marks what
   you can act on. Nothing is coloured for decoration.
4. **Honest numbers.** A reading that might be out of date looks out of date:
   faded, with `≥` and its age. Fleet never shows an old number as if it were live.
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

All colours are semantic. On Apple platforms they map to the system's own
(`-apple-system-label`, `-apple-system-control-accent`, `-apple-system-green`,
and so on), which follow the accent colour, dark mode and Increase Contrast.
Elsewhere they fall back to the same values in sRGB.

| Token | Meaning |
|---|---|
| `--label`, `--label-2`, `--label-3` | primary, secondary, tertiary text |
| `--separator` | hairlines between rows |
| `--fill`, `--fill-2` | control backgrounds, meter tracks |
| `--surface` | the panel background; clear over a material |
| `--card`, `--thumb` | cards; the selected segment |
| `--accent`, `--on-accent` | Fleet violet, or the system accent (Settings); text on it |
| `--ok`, `--warn`, `--bad` | room left: under 80%, 80–99%, at the limit |

### Materials

`apply_material()` in `main.rs` puts the platform's material behind the page
and tells the page which one it got (`html[data-material]`):

| Platform | Material | Page |
|---|---|---|
| macOS 26+ | Liquid Glass (`NSGlassEffectView`, Regular), radius 20 | clear; cards are a veil |
| macOS 10.14–15 | Vibrancy (`NSVisualEffectView`, Popover) | clear |
| Windows 11 | Mica, else Acrylic | clear |
| Linux, older Windows | none | paints `--surface` |

Liquid Glass follows the person's Clear / Tinted setting (macOS 27) and Reduce
Transparency by itself; the page needs no code for either.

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

- Text uses the system label colours, which Apple tunes for its materials.
  Increase Contrast swaps the veil for an opaque card and hairlines for 1 px
  borders.
- Every icon-only button has a `title` and an `aria-label`.
- Focus is shown with a 3 px accent ring on keyboard focus only.
- Reduce Motion turns transitions off.
- Status is never colour alone: meters carry the number, sessions carry a word.
