# Magentos demo

A presentation site (Next.js, static export) with the real web console embedded on fake data. No backend: the console is built in demo mode (`web/src/demo`), where `fetch` is answered by an in-browser fake API with in-memory state. Buttons work (create, release, requeue, approve, reject, disable, and in the inventory: approve, edit, assign and delete skills, edit guardrails and simulate a change against them), analytics figures from 30 days of made-up, seeded facts (Insights, task tabs, Capacity, and skill and guardrail usage in the inventory, with a live view), a pretend agent claims and proposes tasks (and, on a fixed script, goes quiet, loses a lease, has its checks refused, or fails, so the inbox has something to say), and a reload resets everything.

The site's "Try the console" section is a numbered tour (`components/ConsoleFrame.tsx`): each step opens a console screen and says what to do there. "A console that adapts" presents the workspace map, scoped addresses, pinning and the inbox.

## Run

```bash
cd demo
npm install
npm run build:console   # builds web/ with --mode demo into public/console
npm run dev             # http://localhost:3000, console at /console/
```

`npm run build` makes the static site in `out/`.

## Deploy on Vercel (free tier)

Import the repository, set **Root Directory** to `demo`, framework Next.js. `vercel.json` makes Vercel run `npm run vercel-build` and serve the static `out/` folder as it is. That matters: the console is generated into `public/` during the build, and the Next.js preset only serves `public/` files that existed before the build, so the preset would answer 404 on `/console/demo.html`.

## Extending the fake API

Fixtures are in `web/src/demo/data.ts` (two projects, `storefront` and `marketing-site`, so the project switcher and scoped addresses have something to switch), routes and the simulated agents in `web/src/demo/mock-api.ts`. Unmodelled endpoints answer an empty object.
