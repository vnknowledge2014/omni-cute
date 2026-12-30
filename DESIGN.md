# DESIGN.md — Omni-Cute

## Overview
Quiet hardware-instrument landing page for Omni-Cute v8.2.1: recycling screenless Nexus and Pixel 1-10 phones into Zero-ADB 4K vlog cameras, micro-servers, and GraphProtocol v2.2.0 AI nodes.

## Colors
- Light: canvas `#f7f7f7`, surface `#ebebeb`, sunk `#dfe3e0`, ink `#0d2a1c`, ink-2 `#244234`, muted `#4a5a52`, accent `#6b5d00`, fill `#f6e016`, ok `#156a3e`, warn `#8a4b00`.
- Dark: canvas `#0b1410`, surface `#13201a`, sunk `#080f0c`, ink `#eef3f0`, ink-2 `#c8d6ce`, muted `#9ab0a4`, accent `#f6e016`, fill `#f6e016`, ok `#4cd48c`, warn `#f4b860`.

## Typography
- Display and prose: `Source Serif 4` (400, 600, 700; full Vietnamese and Latin), display tracking `-0.02em`, leading `0.98`, body `17px–19px` at `1.55` lh (`<= 70ch`).
- Code blocks only: native browser monospace strictly inside `<pre>` and `<code>`; `tabular-nums` on figures.

## Layout
- 4px grid. Desktop: balanced 2-column hero, lifted hardware strip, narrow call-and-response column, 2-track figure lines, sticky yellow workbench + reading column, question index + sticky answer pane.
- Tablet/Phone (`<= 768px`, `390px`): single stack, `20px` margins, `>= 44px` tap targets, stacked `@container` tier table.

## Elevation & Depth
- Flat tonal steps (`canvas -> surface -> sunk`) and yellow field (`#f6e016`). Zero blurred shadows, gradients, or decorative `1px` hairlines.

## Shapes
- Square `0px` hardware frames; `4px` controls, code panels, and primary buttons; `999px` only on `8px` FAQ status dots.

## Components
- Flat yellow primary CTA button (`#f6e016` / `#0d2a1c`), native `popover="auto"` collapsed navbar, copyable `<pre><code>` blocks, live Pixel Appliance configurator (`data-ui`), responsive `@container` table, native `<details>` FAQ accordion on mobile.

## Motion & Game-Feel
- Slow crossfade (`1.6s`, `5.5s` hold) on primary Pixel rig photo (pauses when hidden). Section part rises (`18px`, `0.75s` `cubic-bezier(0.16, 1, 0.3, 1)`), transform and opacity only, inside `prefers-reduced-motion: no-preference`.

## Do's and Don'ts
- Do: single bottle-ink + yellow palette, WCAG >= 4.5:1, zero-emoji SVG icons, honest Android 14+ OS boundaries, real verified metrics.
- Don't: gradients, resting shadows, `1px` hairline dividers, `01/02/03` numbering, eyebrow pills, violet/terracotta hues, marketing buzzwords.
