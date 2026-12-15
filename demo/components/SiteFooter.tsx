import Link from "next/link";
import { Logo } from "./Logo";
import { REPO } from "./SiteHeader";

const COLUMNS: [string, [string, string][]][] = [
  [
    "Product",
    [
      ["Guarantees", "/#how"],
      ["How it works", "/#flow"],
      ["Architecture", "/#architecture"],
    ],
  ],
  [
    "Try it",
    [
      ["Live console", "/console/"],
      ["Guided tour", "/#console"],
    ],
  ],
  [
    "Project",
    [
      ["Source code", REPO],
      ["Documentation", `${REPO}/tree/main/docs`],
      ["Glossary", `${REPO}/blob/main/GLOSSARY.md`],
    ],
  ],
];

export function SiteFooter() {
  return (
    <footer className="site-footer">
      <div className="footer-grid">
        <div className="footer-brand">
          <span className="brand">
            <Logo /> magentos
          </span>
          <p>A control plane for AI coding agents working in existing Git repositories.</p>
        </div>
        {COLUMNS.map(([title, links]) => (
          <div key={title}>
            <h4>{title}</h4>
            <ul>
              {links.map(([label, href]) => (
                <li key={label}>
                  {href.startsWith("http") ? (
                    <a href={href} rel="noopener">
                      {label}
                    </a>
                  ) : (
                    <Link href={href}>{label}</Link>
                  )}
                </li>
              ))}
            </ul>
          </div>
        ))}
      </div>
      <div className="footer-base">
        <span>Everything here runs in your browser on fictional data. No backend, no tracking.</span>
        <span>Rust · PostgreSQL · NATS JetStream · Git</span>
      </div>
    </footer>
  );
}
