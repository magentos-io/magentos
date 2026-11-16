/**
 * What enrolling an agent hands the operator to paste into a working copy:
 * the same files `magentos agents enroll` writes. The token goes only in
 * `.env`, which stays git-ignored; `.mcp.json` references it by name.
 */

/** Token lifetimes the form offers, in seconds; the CLI defaults to 8 hours. */
export const TOKEN_LIFETIMES = [
  { label: "1 hour", ttl: "1h", seconds: 3_600 },
  { label: "8 hours", ttl: "8h", seconds: 28_800 },
  { label: "1 day", ttl: "1d", seconds: 86_400 },
  { label: "7 days", ttl: "7d", seconds: 604_800 },
] as const;

/** The `.env` lines that carry the token and the API address. */
export const envFile = (token: string, apiUrl: string) =>
  `MAGENTOS_TOKEN=${token}\nMAGENTOS_API_URL=${apiUrl.replace(/\/+$/, "")}\n`;

/** The `.mcp.json` that starts the stdio adapter; it holds no secret. */
export const mcpConfig = (apiUrl: string) =>
  `${JSON.stringify(
    {
      mcpServers: {
        magentos: {
          type: "stdio",
          command: "magentos-mcp",
          args: [],
          env: {
            MAGENTOS_API_URL: apiUrl.replace(/\/+$/, ""),
            // biome-ignore lint/suspicious/noTemplateCurlyInString: the harness expands it, not JavaScript
            MAGENTOS_TOKEN: "${MAGENTOS_TOKEN}",
          },
        },
      },
    },
    null,
    2,
  )}\n`;
