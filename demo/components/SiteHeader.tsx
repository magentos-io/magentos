import Link from "next/link";
import { Logo } from "./Logo";

export const REPO = "https://github.com/magentos-io/magentos";

const LINKS = [
  ["Guarantees", "/#how"],
  ["How it works", "/#flow"],
  ["Architecture", "/#architecture"],
  ["Live demo", "/#console"],
] as const;

/** The site's top bar: the mark, the sections, and the way into the console. */
export function SiteHeader() {
  return (
    <header className="site-header">
      <div className="site-header-inner">
        <Link href="/" className="brand" aria-label="Magentos home">
          <Logo />
          magentos
          <span className="demo-pill">demo</span>
        </Link>
        <nav aria-label="Sections">
          {LINKS.map(([label, href]) => (
            <a key={href} href={href} className="navlink">
              {label}
            </a>
          ))}
        </nav>
        <div className="header-actions">
          <a href={REPO} className="navlink gh" rel="noopener">
            GitHub
          </a>
          <Link href="/console/" className="button small">
            Open console
          </Link>
        </div>
      </div>
    </header>
  );
}
