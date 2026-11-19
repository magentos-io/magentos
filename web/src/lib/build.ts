/**
 * Screens a console build includes, set when `npm run build` runs. Vite
 * replaces each with a constant, so a screen built out is dropped from the
 * bundle entirely; a built-in one still waits for its capability.
 */

/** The web shell (docs/SHELL.md): `VITE_MAGENTOS_SHELL=1`. */
export const SHELL_BUILT = import.meta.env.VITE_MAGENTOS_SHELL === "1";
