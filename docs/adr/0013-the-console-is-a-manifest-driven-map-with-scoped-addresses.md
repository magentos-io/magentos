# The console is a manifest-driven map with scoped addresses

Adding a page to the console meant editing five places (the router, the
navigation types, the `g x` hotkeys, the sidebar's icons and badges, the
palette), and the address of a page did not say which organization or project
it showed.

## Decision

Each feature declares itself once in `web/src/app/manifests.ts`: its entry, its
tabs, its hotkeys, what the caller needs to open it, and the route that shows
it. `web/src/domain/workspace-map.ts` turns the manifests and the caller's
capabilities into the **workspace map**, and the sidebar, the phone's bottom
bar, the command palette, the tabs and the hotkeys are all drawn from it.

Addresses name their scope and nest tabs under their entry:
`/o/<organization>/p/<project>/agents/capacity`, `/o/<organization>/members/roles`,
`/account`. The router translates at its edge (`rewrite`), so components keep
their typed in-app routes (`/capacity`) and nothing but the map knows the
address shape. The old flat addresses still open, and are rewritten to the
scoped ones once the workspace knows its scope. The address is the source of
truth for the organization and project shown; the browser's memory only chooses
where a bare `/` goes.

Features offer small pieces to one another's pages through named **slots**
(`<Slot name="atelier.aside" />`), registered in `web/src/app/widgets.ts`, so
no feature imports another.

Each person arranges the navigation (bottom bar pins, hidden entries, order,
folded sections) in preferences held behind a `PrefsStore`, in the browser
first. They are checked against the live map on every read, so a pin to a page
the caller cannot open disappears.

## Why

One list means a new page is one manifest and one route, and the sidebar,
palette, tabs and hotkeys cannot disagree about what exists or who may open it.
Rewriting at the router's edge changes every address without touching the thirty
files that link by typed route.

## Alternatives rejected

- **Routes named by their scoped path** (`/o/$org/p/$project/tasks`). Typed
  links would need the parameters everywhere, a change to every page for no
  difference to the person using the console.
- **File-based routes generated from the manifests.** A code generator and a
  build step for a list that fits in one file.
- **Preferences on the server first.** Worth having, but it needs a contract,
  a table and a migration; the store's seam lets it come later.

## Consequences

- A page needs its route in `router.tsx` and its manifest; a test fails when
  two manifests claim one address.
- Ids, not names, are in the address, so a link survives a rename and reads
  poorly.
- Hiding an entry hides it from the sidebar only; the palette still finds it.
