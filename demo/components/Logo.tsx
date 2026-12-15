/** The console's mark: a magenta tile with the M. */
export function Logo({ size = 22 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 28 28" role="img" aria-label="Magentos">
      <rect x="1" y="1" width="26" height="26" rx="7" fill="var(--primary)" />
      <path
        d="M8 19V9l6 6 6-6v10"
        fill="none"
        stroke="#fff"
        strokeWidth="2.6"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}
