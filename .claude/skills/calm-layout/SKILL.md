---
name: calm-layout
description: Layout and spacing rules for any screen, page or component. Use before you write or change markup or CSS for an interface, when you review a layout, or when something looks crowded, uneven or lost on a phone. Turns the published guidance of Apple, Google, Microsoft, IBM, Atlassian and Ant Design into one set of numbers and checks, so spacing is decided once and not by feel.
---

# Calm layout

Decide the structure first, then the spacing, then the small sizes. Take every number
from the tables here. If a design needs a number that is not here, the structure is
usually wrong, not the scale.

The project's own tokens win over this file. In Roundabout they are the `--s1` to `--s8`
variables in `src/styles/base.css`.

## 1. Put things in order (before any CSS)

Write one line each:

1. **The job.** What does the person come to this screen to do?
2. **The one main action.** One filled button per screen. Everything else is quieter.
3. **What they need to decide.** Only this stays in view.
4. **The rest.** Behind a heading, a disclosure or a later screen, with a label that says
   what is inside.

The most important thing goes where reading starts: top, and the leading side. Things
that belong together sit together. Content looks different from controls.

## 2. Choose a shape

| The screen is for | Use | Wide | Narrow |
|---|---|---|---|
| Browsing many equal things | Feed | Card grid, `repeat(auto-fill, minmax(…, 1fr))` | One or two columns |
| Picking one of a list and working on it | List and detail | Two panes | Two screens, with a way back |
| One main thing with settings beside it | Supporting pane | Main about two thirds, side 320 to 400 px | Settings above or below the main thing, never squeezed beside it |
| One short task | Single column | At most 640 to 720 px wide | Full width with side margins |
| A focused step over the page | Sheet or dialog | Centered, only as big as its content | Bottom sheet or full screen |

Pick one per screen. Name it in a comment or the commit message.

## 3. Space

Base step 4 px. Use these and nothing between them:

| Token | px | Use for |
|---|---|---|
| s1 | 4 | An icon and its word, a label and its field |
| s2 | 8 | Inside one control, items of a dense grid |
| s3 | 12 | Rows of related controls |
| s4 | 16 | Padding of a card, page margin on a phone |
| s5 | 24 | Between groups, padding of a panel |
| s6 | 32 | Between sections on a phone |
| s7 | 48 | Between sections on a wide screen |
| s8 | 64 | Top and bottom of a page |

- **Closer means related.** The space inside a group is always smaller than the space
  around it. Go up at least one full step, better two.
- **Same kind, same space.** Two gaps that mean the same thing use the same token.
- **More empty space means more important.** Do not add a box where space will do.
- **The container owns the space.** Use `gap` on the parent. Children have no outer margins.
- **Dense in parts, never everywhere.** A grid of thumbnails may be tight if the page around it is open.
- **Correct by eye last.** A round or pointed shape may need 1 or 2 px to look centered. Write why.

## 4. Sizes that people touch and read

- Touch target: at least 44 × 44 px, also when the visible part is smaller. 48 for a phone-only app.
- At least 8 px between two targets.
- Body text 16 px. Nothing that must be read below 13 px.
- Lines of 45 to 75 characters. A panel can be shorter.
- At most three text sizes in one panel. Use weight and space before a new size.
- Use `rem` for text, so it follows the person's setting. No fixed heights on anything that holds text.

## 5. Every width

Design at 390 and 1280, then check the rest. Let content, not device names, set a breakpoint.

| Width | What changes |
|---|---|
| under 480 | One column. Margins 16. Main action in reach without scrolling past everything |
| 480 to 899 | One column, or two where both stay readable |
| 900 to 1365 | Two panes |
| 1366 and up | Same layout with more margin. Text does not get wider |

At a breakpoint, do one of three things: **reflow** (columns stack), **move** (the side
panel goes above or below), or **hide with a way back** (a menu, a disclosure). Never only shrink.

Respect `env(safe-area-inset-*)`. Nothing scrolls sideways except a table, a code block or a
strip made for it, inside its own container.

## 6. Check before you call it done

Take real screenshots at 390, 820 and 1280, in light and dark, and go through this:

- [ ] With eyes half shut, the main action is still the first thing you find
- [ ] You can name the groups from space alone, with borders switched off
- [ ] Every gap is a token. `grep -nE '(gap|padding|margin)[^;]*[0-9]+px'` finds only the token definitions and notes on optical fixes
- [ ] One filled button
- [ ] Text at 200% breaks nothing and hides nothing
- [ ] Tab order follows reading order, and the focus ring is visible on every control
- [ ] Nothing is said by color alone
- [ ] Long names, zero items and 500 items have all been tried
- [ ] Nothing important sits under a notch, a home bar or a keyboard

Fix the structure before you fix a number.

## Where this comes from

Read on December 28, 2026, and put into our own words. Go to the source when a case is not covered.

- Apple Human Interface Guidelines, Layout: order by importance, group with space, reveal detail in steps, adapt to size and text settings. https://developer.apple.com/design/human-interface-guidelines/layout
- Material Design 3, Canonical layouts: feed, list and detail, supporting pane. https://m3.material.io/foundations/layout/canonical-examples/overview
- Microsoft Fluent 2, Layout: the 4 px ramp, closeness as meaning, touch targets, what to do at a breakpoint. https://fluent2.microsoft.design/layout
- IBM Carbon, Spacing: gaps on the container, dense parts in an open page. https://carbondesignsystem.com/building-blocks/foundations/spacing/overview
- Atlassian, Spacing: small, medium and large ranges with a use for each, optical corrections. https://atlassian.design/foundations/spacing/
- Ant Design, Layout: a fixed side with a fluid work area, one unit for every size. https://ant.design/docs/spec/layout/
