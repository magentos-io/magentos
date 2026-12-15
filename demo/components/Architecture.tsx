const BOXES: [string, string, number, number][] = [
  ["Console · CLI · MCP", "front ends", 20, 20],
  ["Runners", "untrusted", 20, 150],
  ["API (Axum)", "REST, idempotent", 250, 85],
  ["Identity", "own DB, signs JWTs", 480, 20],
  ["Storage", "PostgreSQL", 480, 150],
  ["Worker", "outbox → NATS", 710, 85],
  ["Analytics", "own DB, from events", 710, 215],
  ["Git host · Secrets", "providers", 250, 215],
];

export function Architecture() {
  return (
    <svg viewBox="0 0 930 300" role="img" aria-label="Services and how they connect" className="arch">
      <g className="edges">
        <path d="M200 50 L250 105" />
        <path d="M200 180 L250 125" />
        <path d="M430 105 L480 50" />
        <path d="M430 115 L480 170" />
        <path d="M660 170 L710 115" />
        <path d="M850 125 L850 215" />
        <path d="M340 145 L340 215" />
      </g>
      {BOXES.map(([title, sub, x, y]) => (
        <g key={title} transform={`translate(${x} ${y})`}>
          <rect width="180" height="70" rx="10" />
          <text x="14" y="30" className="t">
            {title}
          </text>
          <text x="14" y="52" className="s">
            {sub}
          </text>
        </g>
      ))}
    </svg>
  );
}
