# Pico Design System

Brand character: precision acoustic instrument for desktop operators. Calm, legible, tactile, local-first.

## Three Dials

- **ENERGY 2**: Quiet instrument density without visual noise or marketing flair.
- **RHYTHM 3**: Structured grouped navigation and predictable key-value rows across all 17 settings sections.
- **MOTION 1**: Calm hover and state transitions only (120ms ease). Zero infinite loops. Full `prefers-reduced-motion` support disables all transitions and animations.

## Palette

Three core neutrals plus one signal accent. Every theme maintains at least 4.5:1 contrast for body and muted text, and at least 3:1 for focus rings and interactive borders.

### Dark (default)

| Token | Hex | Role |
| --- | --- | --- |
| `--bg` | `#0e1210` | Application canvas background |
| `--surface` | `#151b18` | Navigation rail, cards, and panels |
| `--border` | `#2a342e` | Structural 1px borders and row dividers |
| `--ink` | `#edf2ee` | Primary text and headings (15.7:1 on `--bg`) |
| `--muted` | `#9ca9a0` | Secondary labels, keys, and empty-state hints (6.6:1 on `--surface`) |
| `--accent` | `#8fd14f` | Signal moss for active state, primary CTA, and focus ring only |
| `--accent-ink` | `#0e1210` | Text on `--accent` buttons (10.5:1) |
| `--focus` | `#8fd14f` | Keyboard `:focus-visible` outline |

Why: deep green-tinted obsidian keeps long desktop sessions low-glare while signal moss gives one unmistakable active marker.

### Light

| Token | Hex | Role |
| --- | --- | --- |
| `--bg` | `#f5f7f4` | Application canvas background |
| `--surface` | `#ffffff` | Navigation rail, cards, and panels |
| `--border` | `#c6d0c8` | Structural 1px borders and row dividers |
| `--ink` | `#131915` | Primary text and headings (16.4:1 on `--bg`) |
| `--muted` | `#4c594f` | Secondary labels, keys, and empty-state hints (7.1:1 on `--surface`) |
| `--accent` | `#2e7d32` | Deep moss for active state, primary CTA, and focus ring only |
| `--accent-ink` | `#ffffff` | Text on `--accent` buttons (5.1:1) |
| `--focus` | `#2e7d32` | Keyboard `:focus-visible` outline |

Why: high-value neutral paper and deep green preserve daylight legibility without dropping contrast below AA.

### High Contrast

| Token | Hex | Role |
| --- | --- | --- |
| `--bg` | `#000000` | Application canvas background |
| `--surface` | `#000000` | Navigation rail, cards, and panels |
| `--border` | `#ffffff` | Structural 1px borders and row dividers |
| `--ink` | `#ffffff` | Primary text and headings (21:1 on `--bg`) |
| `--muted` | `#e6e6e6` | Secondary labels and keys (16.9:1 on `--bg`) |
| `--accent` | `#8fd14f` | Active state and primary CTA |
| `--accent-ink` | `#000000` | Text on `--accent` buttons (11.6:1) |
| `--focus` | `#ffff00` | Maximum-visibility keyboard focus ring |

Why: pure black/white surfaces with yellow focus outlines satisfy low-vision and keyboard-only operator needs.

## Typography

- **UI sans**: `ui-sans-serif, system-ui, -apple-system, "Segoe UI", sans-serif` (zero external font fetches, instant local render).
- **Monospace**: `ui-monospace, SFMono-Regular, Menlo, Consolas, monospace` (strictly for shell commands, tool IDs, setting keys, and probability readouts).
- **Scale**: `20px` section heading, `14px` body and control labels, `13px` nav items, `11px` uppercase group headers and setting keys.

## Spacing, Radii, and Elevation

- **Spacing**: 4px base grid (`4, 8, 12, 16, 20, 24, 32`).
- **Radii**: `6px` for controls, inputs, buttons, and nav items; `10px` for panels, cards, banners, and modals. No pill-everything styling.
- **Elevation**: flat surfaces separated by 1px `--border` lines. Box shadows reserved strictly for floating overlays (mobile drawer and confirmation modal). Zero decorative glows, pulsing dots, or background grids.

## Interaction and Accessibility Rules

- **Touch and click targets**: interactive buttons, inputs, selects, and mobile nav triggers use at least `44px` height on narrow/touch viewports (`@media (max-width: 768px)` and `@media (pointer: coarse)`).
- **Keyboard navigation**: visible `2px` `:focus-visible` outline with `2px` offset; arrow keys navigate the section tablist; `Escape` closes the mobile drawer and confirmation dialog and restores focus to the trigger.
- **Active navigation state**: combines shape (left accent bar), weight (`600`), border color, `.active` class, and `aria-selected="true"`.
- **UI states**: explicit loading, empty (with recovery action), and error states; inline status banner uses `role="status"` and `aria-live="polite"`.
- **Destructive actions**: Reset All requires confirmation in a keyboard-accessible modal dialog before dispatching to the bridge.
