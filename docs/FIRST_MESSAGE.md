# First message for a new Claude Code session

Paste this into a new session. An empty folder is fine: it starts by cloning the repository.

---

If this folder is empty, first clone https://github.com/ealitt/roundabout into it.

The repository is Roundabout, a browser app that turns photos or a video of a small object into a printable 3D model. It is for my fabrication class: students on Mac and Windows, no install, nothing technical. It is built on WebSfM's engine (MIT), copied into `engine/`.

Read these first, in this order: `CLAUDE.md`, `docs/BUILD_GUIDE.md`, `AGENTS.md`, and the skill in `.claude/skills/calm-layout/SKILL.md`. The guide has the research on PhotoCatch, the plan for the fork, the reasons behind each choice, the test results so far, and what is left.

What already works: adding photos or a video, picking the sharpest frames, five quality levels (Preview, Low, Medium, High, Extra high) in `src/engine/quality.js`, building a model, removing the table, a flat closed base, crop, turn, real size from one measurement, and export to 3MF, STL, OBJ, GLB and USDZ. Two real photo sets come with it as examples. There is an MCP server in `mcp/` with a guide for agents. It is live at https://ealitt.github.io/roundabout/, and every push to `main` publishes it. The results so far, all on a machine with no graphics card, are in section 8 of the guide.

Start like this:

1. Run `npm install`, `npm test`, `npm run build`, then `npm run dev`, and open the app in Chrome.
2. Ask me for a folder of photos of a real object and its measured height. Run it at Preview, then Low, Medium and High. Write down the time, how many photos were placed, and the size error for each, in section 9, step 1 of the guide.
3. Fix what breaks, and tune the five levels from those numbers. Then work through section 9 in order.

Rules that matter most:

- Never edit `engine/`. Changes to it go in `scripts/sync-engine.mjs`.
- Keep it simple. One main button on each screen, plain words, a good default before a new setting. Use the calm-layout skill for every screen you touch, and check it at phone, tablet and laptop width in light and dark.
- Every new ability also gets an MCP tool and a line in `AGENTS.md`.
- Photos never leave the device. No analytics and no outside requests.
- Say what you measured. If something was not tested on a real device, say that.
- A push to `main` goes live, so test first. Ask me before you add a package that is not widely used.
