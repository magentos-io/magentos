/** Capabilities `GET /v1/me` may list, which screens check with `can`. */
export const LOG_READ = "io.magentos.log.read";
export const AGENT_MANAGE = "io.magentos.agent.manage";
export const CODE_READ = "io.magentos.code.read";
export const CATALOG_MANAGE = "io.magentos.catalog.manage";
/** Listed only when the API offers the web shell (docs/SHELL.md). */
export const SHELL_USE = "io.magentos.shell.use";
export const ATTEMPT_WATCH = "io.magentos.attempt.watch";
/** Grant capabilities, answer agents' requests, and switch requests on or off. */
export const ACCESS_MANAGE = "io.magentos.access.manage";
/** Save, approve, and roll back versioned documents: duties, flows, limits. */
export const DOCUMENT_MANAGE = "io.magentos.document.manage";
/** Set a scope's kit settings. */
export const KIT_MANAGE = "io.magentos.kit.manage";
/** Ask for an image of a kit. */
export const KIT_IMAGE_BUILD = "io.magentos.kit.image.build";
