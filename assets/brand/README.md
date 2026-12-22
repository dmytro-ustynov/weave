# Weave brand assets

The Weave mark is two strands forming a **W**, crossed by one thread.
Use these files instead of redrawing it.

| File | Use |
| --- | --- |
| `weave-logo.svg` / `.png` | Mark and wordmark, for dark backgrounds |
| `weave-logo-on-light.svg` / `.png` | Mark and wordmark, for light backgrounds |
| `weave-mark.svg` / `.png` | Mark alone, for dark backgrounds |
| `weave-mark-on-light.svg` / `.png` | Mark alone, for light backgrounds |
| `weave-mark-mono.svg` | One colour (`currentColor`), for print, stamps, watermarks |
| `weave-icon.svg`, `weave-icon-1024.png`, `weave-icon-512.png` | App icon (rounded square) |
| `favicon.svg` | Browser tab icon (also in `ui/public/`) |
| `motion/logo-reveal.mp4` | 4-second logo reveal with sound, 1920x1080, for the start or end of videos |
| `motion/logo-reveal-alpha.webm` | The same reveal on a transparent background, to lay over other footage |
| `motion/logo-reveal.html` | Source of the reveal. Open it to play; `window.render(t)` steps it frame by frame; `?bg=transparent` drops the background |

The editor draws the mark with `ui/src/Logo.tsx`; its thread follows the text
colour, so it fits both themes. Desktop app icons are in
`crates/weave-desktop/icons/`, made from `weave-icon.svg`.

## Colours

| Name | Hex | Where |
| --- | --- | --- |
| Strand start | `#7C9CFF` | Left end of the gradient, accent text |
| Strand end | `#C084FC` | Right end of the gradient |
| Thread on dark | `#FFFFFF` | |
| Thread on light | `#1D2333` | |
| Background | `#0B0D12`, glow `#1B2340` | Videos, icon |

The gradient runs left to right across the whole mark (`x1=10`, `x2=290` in
the 300x200 drawing). The wordmark is Inter ExtraBold, converted to outlines.

## Spacing

Leave clear space around the mark of at least the thread's height. Don't
recolour the strands, stretch the mark, or put the white-thread version on a
light background.
