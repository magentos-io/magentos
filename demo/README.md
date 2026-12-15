# Magentos demo

A presentation site (Next.js, static export) with the real web console embedded on fake data. No backend: the console is built in demo mode (`web/src/demo`), where `fetch` is answered by an in-browser fake API with in-memory state. Buttons work (create, release, requeue, approve, reject, disable), a pretend agent claims and proposes tasks, and a reload resets everything.

## Run

```bash
cd demo
npm install
npm run build:console   # builds web/ with --mode demo into public/console
npm run dev             # http://localhost:3000, console at /console/
```

`npm run build` makes the static site in `out/`.

## Deploy on Vercel (free tier)

Import the repository, set **Root Directory** to `demo`, framework Next.js. `vercel-build` builds the console, then the site. Nothing else to configure.

## Extending the fake API

Fixtures are in `web/src/demo/data.ts`, routes and the simulated agents in `web/src/demo/mock-api.ts`. Unmodelled endpoints answer an empty object.
