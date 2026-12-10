/**
 * The Atelier's character for an agent: a small figure whose pose follows its
 * phase (unpacking while it prepares, typing while it codes, a magnifier on
 * the checks, lifting the package to publish, cheering once delivered, a
 * coffee while paused, a raised hand when it needs help). Decorative: the
 * card next to it says the same in words.
 */
import type { Phase } from "@/domain/atelier";
import { cn } from "@/lib/utils";

/** Tints picked by ID, so an agent keeps its colour, each with its soft ground. */
const TINTS = [
  ["#d1246e", "#fbe7ef"],
  ["#2f6feb", "#e6eefd"],
  ["#0e8a7e", "#e1f3f0"],
  ["#e07a1f", "#fceedf"],
  ["#7a5af8", "#eeeafe"],
] as const;

function tintPair(seed: string) {
  let hash = 0;
  for (const char of seed) hash = (hash * 31 + char.charCodeAt(0)) >>> 0;
  return TINTS[hash % TINTS.length] ?? TINTS[0];
}

export const tintOf = (seed: string): string => tintPair(seed)[0];
/** The pale ground the agent's card and scene sit on. */
export const softOf = (seed: string): string => tintPair(seed)[1];

const SKIN = "#ffdcc2";
const INK = "#14161b";
const DARK = "#2a2d37";

const MOTION: Partial<Record<Phase, string>> = {
  idle: "agent-breathe",
  draining: "agent-breathe",
  disabled: "agent-breathe",
  harness: "agent-type",
  finished: "agent-jump",
  stuck: "agent-shake",
};

/** One arm hanging on the left, as most poses keep it. */
const LeftArm = ({ tint }: { tint: string }) => (
  <>
    <rect x="28" y="60" width="9" height="24" rx="4.5" fill={tint} />
    <circle cx="32.5" cy="85" r="4" fill={SKIN} />
  </>
);

const ArmsUp = ({ tint }: { tint: string }) => (
  <>
    <rect x="27" y="34" width="9" height="26" rx="4.5" fill={tint} transform="rotate(-18 31 60)" />
    <rect x="76" y="34" width="9" height="26" rx="4.5" fill={tint} transform="rotate(18 81 60)" />
    <circle cx="26" cy="33" r="4" fill={SKIN} />
    <circle cx="86" cy="33" r="4" fill={SKIN} />
  </>
);

export function AgentCharacter({
  phase,
  tint,
  size = 112,
  className,
}: {
  phase: Phase;
  tint: string;
  size?: number;
  className?: string;
}) {
  const sleepy = phase === "idle" || phase === "draining" || phase === "disabled";
  const flat = phase === "stuck" || phase === "checks";
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 112 112"
      aria-hidden="true"
      data-phase={phase}
      className={cn("flex-none overflow-visible", phase === "disabled" && "opacity-60", className)}
    >
      <ellipse cx="56" cy="104" rx="28" ry="4" fill={INK} opacity="0.12" />
      <g className={MOTION[phase] ?? "agent-bob"}>
        <rect x="44" y="86" width="9" height="15" rx="4" fill={DARK} />
        <rect x="59" y="86" width="9" height="15" rx="4" fill={DARK} />
        <rect x="36" y="54" width="40" height="38" rx="14" fill={tint} />
        <circle cx="56" cy="69" r="4.5" fill="#fff" opacity="0.85" />
        <circle cx="56" cy="38" r="19" fill={SKIN} />
        <path d="M37 35a19 19 0 0 1 38 0z" fill={INK} />
        <rect x="56" y="31" width="25" height="5" rx="2.5" fill={INK} />
        <circle cx="45" cy="47" r="3" fill="#ff9f9f" opacity="0.5" />
        <circle cx="67" cy="47" r="3" fill="#ff9f9f" opacity="0.5" />
        {sleepy ? (
          <path
            d="M47 42q3 2 6 0M59 42q3 2 6 0"
            stroke={INK}
            strokeWidth="2"
            fill="none"
            strokeLinecap="round"
          />
        ) : (
          <g className="agent-blink">
            <circle cx="50" cy="41" r="2.5" fill={INK} />
            <circle cx="62" cy="41" r="2.5" fill={INK} />
          </g>
        )}
        {phase === "idle" ? (
          <circle cx="56" cy="49" r="2.2" fill={INK} />
        ) : (
          <path
            d={flat ? "M51 50q5 -3 10 0" : "M51 48q5 4.5 10 0"}
            stroke={INK}
            strokeWidth="2"
            fill="none"
            strokeLinecap="round"
          />
        )}
        <Props phase={phase} tint={tint} />
      </g>
      <Around phase={phase} tint={tint} />
    </svg>
  );
}

/** Arms and what the figure holds, for each phase. */
function Props({ phase, tint }: { phase: Phase; tint: string }) {
  switch (phase) {
    case "idle":
    case "disabled":
      return (
        <>
          <LeftArm tint={tint} />
          <rect x="75" y="60" width="9" height="24" rx="4.5" fill={tint} />
          <circle cx="79.5" cy="85" r="4" fill={SKIN} />
        </>
      );
    case "preparing":
      return (
        <>
          <rect x="40" y="62" width="32" height="24" rx="3" fill="#c9a36b" />
          <rect x="40" y="62" width="32" height="6" rx="2" fill="#a9844f" />
          <rect x="53" y="62" width="6" height="24" fill="#e8d3a8" />
          <circle cx="40" cy="72" r="4" fill={SKIN} />
          <circle cx="72" cy="72" r="4" fill={SKIN} />
        </>
      );
    case "harness":
      return (
        <>
          <rect x="34" y="66" width="44" height="25" rx="3" fill={DARK} />
          <circle cx="56" cy="78" r="3" fill="#fff" opacity="0.5" />
          <rect x="28" y="90" width="56" height="4" rx="2" fill="#5a6070" />
          <g className="agent-type">
            <circle cx="34" cy="70" r="4" fill={SKIN} />
            <circle cx="78" cy="70" r="4" fill={SKIN} />
          </g>
        </>
      );
    case "checks":
      return (
        <>
          <LeftArm tint={tint} />
          <rect x="70" y="62" width="18" height="8" rx="4" fill={tint} />
        </>
      );
    case "publishing":
      return (
        <>
          <ArmsUp tint={tint} />
          <rect x="30" y="2" width="52" height="24" rx="4" fill="#c9a36b" />
          <rect x="53" y="2" width="6" height="24" fill="#e8d3a8" />
          <path
            d="M44 18l12-10 12 10"
            stroke="#fff"
            strokeWidth="2.4"
            fill="none"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </>
      );
    case "finished":
      return <ArmsUp tint={tint} />;
    case "draining":
      return (
        <>
          <LeftArm tint={tint} />
          <rect x="64" y="66" width="16" height="8" rx="4" fill={tint} />
          <rect
            x="76"
            y="60"
            width="14"
            height="16"
            rx="3"
            fill="#fff"
            stroke={INK}
            strokeWidth="2"
          />
          <path d="M90 64q5 0 5 4t-5 4" stroke={INK} strokeWidth="2" fill="none" />
        </>
      );
    case "stuck":
    case "waiting":
      return (
        <>
          <LeftArm tint={tint} />
          <rect
            x="76"
            y="34"
            width="9"
            height="26"
            rx="4.5"
            fill={tint}
            transform="rotate(14 81 60)"
          />
          <circle cx="85" cy="33" r="4" fill={SKIN} />
        </>
      );
  }
}

/** What floats around the figure: code, an arrow, a tick, confetti, a z, an alarm. */
function Around({ phase, tint }: { phase: Phase; tint: string }) {
  switch (phase) {
    case "idle":
      return (
        <>
          <text x="76" y="20" className="agent-float" fontSize="14" fontWeight="700" fill="#8a8f9c">
            z
          </text>
          <text
            x="88"
            y="10"
            className="agent-float agent-float-late"
            fontSize="11"
            fontWeight="700"
            fill="#a9aeba"
          >
            z
          </text>
        </>
      );
    case "preparing":
      return (
        <path
          className="agent-float"
          d="M90 9v11M85 15l5 5 5-5"
          stroke={tint}
          strokeWidth="2.4"
          fill="none"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
      );
    case "harness":
      return (
        <>
          <text
            x="78"
            y="14"
            className="agent-float"
            fontSize="12"
            fontWeight="700"
            fontFamily="var(--font-mono)"
            fill={tint}
          >
            {"</>"}
          </text>
          <text
            x="14"
            y="24"
            className="agent-float agent-float-late"
            fontSize="11"
            fontWeight="700"
            fontFamily="var(--font-mono)"
            fill="#5a6070"
          >
            {"{ }"}
          </text>
        </>
      );
    case "checks":
      return (
        <>
          <g className="agent-sway" style={{ transformOrigin: "78px 66px" }}>
            <circle
              cx="88"
              cy="52"
              r="9"
              fill="#fff"
              fillOpacity="0.6"
              stroke={INK}
              strokeWidth="3"
            />
            <path d="M81 59 75 70" stroke={INK} strokeWidth="4" strokeLinecap="round" />
          </g>
          <path
            className="agent-float"
            d="M17 17l4 4 8-8"
            stroke="#0e8a7e"
            strokeWidth="2.6"
            fill="none"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </>
      );
    case "finished":
      return (
        <>
          <rect x="10" y="10" width="6" height="10" rx="2" fill="#f5b700" className="agent-float" />
          <rect
            x="92"
            y="16"
            width="6"
            height="10"
            rx="2"
            fill="#2f6feb"
            className="agent-float agent-float-late"
          />
          <circle cx="87" cy="4" r="3.5" fill="#d1246e" className="agent-float" />
          <circle cx="23" cy="4" r="3.5" fill="#0e8a7e" className="agent-float agent-float-late" />
        </>
      );
    case "draining":
      return (
        <text x="78" y="44" className="agent-float" fontSize="12" fontWeight="600" fill="#8a8f9c">
          ~
        </text>
      );
    case "waiting":
      return (
        <g className="agent-float">
          <path
            d="M4 4h26a4 4 0 0 1 4 4v14a4 4 0 0 1-4 4H14l-6 6v-6H4a4 4 0 0 1-4-4V8a4 4 0 0 1 4-4z"
            fill="#fff"
            stroke="#d1246e"
            strokeWidth="2"
          />
          <text x="17" y="21" textAnchor="middle" fontSize="15" fontWeight="800" fill="#d1246e">
            ?
          </text>
        </g>
      );
    case "stuck":
      return (
        <g className="agent-pulse">
          <circle cx="16" cy="14" r="12" fill="#d93036" />
          <text x="16" y="20" textAnchor="middle" fontSize="15" fontWeight="800" fill="#fff">
            !
          </text>
        </g>
      );
    default:
      return null;
  }
}
