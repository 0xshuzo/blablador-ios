# Blablador style guide

How Blablador looks, sounds and behaves, for anyone publishing for Blablador — the apps, the
documentation and the web pages. It is the **Horizon** design system: precise lines, honest data,
plenty of white space, and colour as an accent rather than a wall.

Source: [Horizon brand guidelines](https://blablador-horizon.netlify.app/) and
[github.com/jonieldasilva/blablador-horizon](https://github.com/jonieldasilva/blablador-horizon).
Tokens are in [horizon.css](https://blablador-horizon.netlify.app/assets/horizon.css) and
[tokens.json](https://blablador-horizon.netlify.app/assets/tokens.json) of that repository.

## Principles

1. **Scientific** — Show the method. Label figures, cite sources, keep units and numbers visible.
2. **Calm and open** — White space, one accent at a time, plain words. Nothing shouts.
3. **Playful, with an edge** — Potato greetings and a square corner where you expect a round one.

Text does the heavy lifting. Most pages are white with long, readable Inter copy; colour appears
as an accent, a thin bar or a highlighted word, never as a wall.

## Logo

The mark is a speech bubble with a dog's face: two dot eyes and a T-shaped nose. Its tail points
down and to the right, which is why interactive elements have one square corner in the same place.
The wordmark is set in Space Grotesk Bold.

- **Black and white only.** Use the black mark on light surfaces and the white (negative) mark on
  dark surfaces. There is no yellow or coloured variant; do not recolour the mark.
- Clear space around the lockup is the height of "Bla".
- **Don't:** stretch or squash the mark, put it on the gradient (use a flat neutral), recolour it,
  or rotate it. The tail always points down-right.
- In this repository the mark is [`logo.svg`](logo.svg) for the documentation pages. Keep it
  monochrome: black on light, white on dark.

## Colour

One gradient, nine steps. The Horizon ramp runs from Pale to Violet, interpolated in OKLab so the
steps are evenly spaced to the eye. Use the full gradient sparingly (progress lines, a highlighted
word); use the steps as flat colours for charts, tags and card bars.

| Step | Name | Hex | Step | Name | Hex |
| --- | --- | --- | --- | --- | --- |
| 0 | Pale | `#FFEFBF` | 5 | Cornflower | `#479BEC` |
| 1 | Dawn | `#D1E0CD` | 6 | Periwinkle | `#5F87F0` |
| 2 | Haze | `#A1D0D8` | 7 | Iris | `#6F72F4` |
| 3 | Sky | `#6CBFE0` | 8 | Violet | `#7A5AF8` |
| 4 | AI blue | `#11ADE7` | | | |

Neutrals: Ink `#121212`, Graphite `#2E3338`, Slate `#5B636B`, Fog `#9AA3AD`, Line `#D5DBE0`,
Paper `#F4F6F8`, Night `#0E1013`. Helmholtz anchor: `#005A9E`.

A typical page is mostly white and ink. Violet is the one accent for actions and highlights; the
other steps appear in data and small details (roughly white 62 %, ink 20 %, paper 10 %, violet 5 %,
gradient 3 %).

| Pairing | Contrast | Use |
| --- | --- | --- |
| Ink on Pale | 16 : 1 | Highlights, user messages, warm surfaces |
| Ink on AI blue | 7 : 1 | Tags and chart labels |
| White on Violet | 4.5 : 1 | Accent buttons and "new" tags (AA for text 14 px+ semibold) |
| Slate on White | 6.2 : 1 | Secondary text and mono labels |

White on Violet is exactly 4.5 : 1: keep it for 14 px semibold or larger, and use a darker violet
for smaller text on white or on the soft violet surface.

## Typography

Three open-source typefaces (SIL Open Font Licence), three jobs. Halyard, from the earlier
identity, is retired.

| Job | Font | Rules |
| --- | --- | --- |
| Titles | **Space Grotesk Bold** | Headlines, the wordmark, big numbers. Never for body text. Tracking −2 %. |
| Body | **Inter** | Everything you read: paragraphs, UI, tables, buttons. 16 px minimum, line height 1.6. |
| Labels | **IBM Plex Mono** | Section marks, figure numbers, units, coordinates and data. Uppercase, 11 px, tracking +6 %. |

| Style | Font · size / line |
| --- | --- |
| Display | Space Grotesk 700 · 64 / 1.05 |
| H2 | Space Grotesk 700 · 44 / 1.1 |
| H3 | Space Grotesk 700 · 22 / 1.2 |
| Lede | Inter 400 · 20 / 1.55 |
| Body | Inter 400 · 16 / 1.6 |
| Label | IBM Plex Mono 400 · 11 / 1.4 · caps |

## Shape and line

- Corners are 4 px. Interactive elements — buttons, inputs, message bubbles — keep the
  bottom-right corner square, echoing the tail of the speech bubble: `4px 4px 0 4px`.
- Lines are 1 px. Ink lines mark structure; grey lines separate content.
- Elevation is a hard offset shadow (`8px 8px 0`), never a blur.

## Micrographics

Small scientific marks give the system its texture. Use them to frame content, not to decorate it:
every mark should mean something (a section, a figure, a measure).

- Section marks: `§02`, `§03`.
- Figure labels: `FIG. 1 · Listening, with a data layer`.
- Rulers, progress lines and data labels: `50.9049° N · 6.4128° E`, `Step 4 · #11ADE7`.

## Imagery and data layer

Photographs are warm and natural. On top, a thin data layer: smooth ridgelines in the ramp
colours, a crosshair on the point of interest, a dashed trace and a figure label. Lines are
organic, never jagged.

For editorial moments, a collage cuts the photo into rectangles and combines it with flat colour
blocks, a halftone patch and a stamp. Keep it to one collage per page.

**Do**

- Real, warm photography with space to breathe.
- One data layer per image, aligned to something real.
- Label figures with mono captions.

**Don't**

- Glowing brains, robots or blue particle clouds.
- Fake dashboards or numbers that look real.
- Gradients over faces.

## Components

These are the building blocks of the website and the apps.

- **Buttons** — primary (ink), secondary (outline), accent (violet), ghost, danger, small. Hover
  lifts by 2 px with a 2 px hard shadow; focus is a 2 px accent outline.
- **Fields** — inputs, selects and text areas use the tail radius; focus switches to a 2 px accent
  border; errors show red text with a short explanation, not colour alone.
- **Checks, radios and switches** — square controls with a 2 px radius; switches turn violet when on.
- **Tabs and chips** — active tab gets an accent underline; pressed chips use the solid ink style.
- **Tags and status** — mono uppercase tags (Issue 01, Open weights, New, Beta) and status dots:
  ok, warn, error, violet, AI blue.
- **Feedback** — toast for a short confirmation, tooltip for a definition (say "how much text the
  model can read" for context length), notice banner for maintenance.
- **Infobox and modal** — black header strip, 1 px ink border, hard offset shadow. Modals close with
  Esc, the ✕ or a click outside, and return focus to where it came from.
- **Code blocks** — header strip with a copy button; mono body on the paper surface, scrollable
  and keyboard-focusable.
- **Charts** — smooth ridgelines in the ramp colours with a mono `FIG.` caption. Illustrative charts
  say so; never present fake numbers as real.

## Voice

Blablador talks like a good colleague in the lab: clear, honest about limits, never selling.

| Say | Avoid |
| --- | --- |
| "Speak your mind, not your data." | "Revolutionary AI that transforms everything." |
| "Your prompts stay in Jülich and are not used for training." | Raw model IDs in the interface — use friendly names, show IDs on request. |
| "For some frontier tasks, not yet." | Unexplained jargon — say "how much text it can read" before "context window". |
| "Midday fries and smiles." | Promises the service cannot keep. |

## Tokens

One set of tokens drives the web (CSS), the macOS app (SwiftUI), Android (Compose) and the desktop
app (egui). The CSS is the source; the other formats are generated from the same JSON.

```css
:root {
  --step-0: #FFEFBF; --step-4: #11ADE7; --step-8: #7A5AF8;
  --ink: #121212; --paper: #F4F6F8; --line: #D5DBE0;
  --accent: var(--step-8);
  --f-title: 'Space Grotesk'; --f-body: 'Inter'; --f-mono: 'IBM Plex Mono';
  --r-tail: 4px 4px 0 4px; --shadow-hard: 8px 8px 0 var(--ink);
}
[data-theme="dark"] { --bg: #0E1013; --text: #F2F2F0; --btn-bg: var(--step-0); }
```

Download [horizon.css](https://blablador-horizon.netlify.app/assets/horizon.css) and
[tokens.json](https://blablador-horizon.netlify.app/assets/tokens.json) from the guidelines site.

## Applying it here

- The documentation pages (`docs/index.html`, `docs/guide.html`, `docs/model-shims.html`,
  `docs/privacy.html` and `docs/assets/`) and the clients follow these rules; the published pages
  are checked by [`scripts/site/check.py`](../scripts/site/check.py).
- Keep the logo black and white, use the Horizon palette and typefaces for new UI, and write copy
  in the voice above.
- When the Horizon guidelines and this page disagree, the guidelines site and Figma are the source;
  update this page and the tokens together.
