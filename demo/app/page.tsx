import Link from "next/link";
import { Logo } from "~/components/Logo";
import { Architecture } from "~/components/Architecture";
import { ConsoleFrame } from "~/components/ConsoleFrame";
import { Crew } from "~/components/Crew";
import { Lifecycle } from "~/components/Lifecycle";

const PILLARS = [
  ["Tasks", "A unit of work on one repository, with a priority, a base commit, and requirements."],
  ["Leases", "The time-bounded right of one agent to work on a task, fenced by a growing epoch."],
  ["Isolation", "Runners are untrusted: no repository-wide or protected-ref credentials, ever."],
  ["Evidence", "Checks, diffs, and attempt output recorded before anything integrates."],
  ["Git integration", "Policy decides who approves and how a change merges, pinned to a commit."],
  ["Audit", "Every write lands in a change log that names who did it and why."],
];

const COLORS = ["--claimed", "--proposed", "--stale", "--done", "--primary", "--failed"];

export default function Home() {
  return (
    <main>
      <nav className="nav">
        <span className="brand">
          <Logo /> magentos
        </span>
        <div>
          <a href="#how">Guarantees</a>
          <a href="#flow">How it works</a>
          <a href="#architecture">Architecture</a>
          <a href="#console">Live demo</a>
        </div>
      </nav>

      <section className="hero">
        <p className="eyebrow">Control plane for AI coding agents</p>
        <h1>Let many agents work on your repositories, without losing control.</h1>
        <p className="lead">
          Magentos coordinates tasks, leases, isolated execution, evidence, and Git integration for
          coding agents working in existing repositories.
        </p>
        <Crew dark />
        <p className="live">demo · 3 agents · fake data in your browser</p>
        <div className="cta">
          <Link className="button" href="/console/">
            Open the live console
          </Link>
          <a className="button secondary" href="#how">
            See how it works
          </a>
        </div>
      </section>

      <section className="split">
        <div>
          <h2>The problem</h2>
          <p>
            Two agents grab the same ticket. A stale worker pushes over a fresh one. A runner holds a
            token that can rewrite <code>main</code>. Nobody can say which agent changed what, or why
            it merged.
          </p>
        </div>
        <div>
          <h2>The answer</h2>
          <p>
            One authoritative place decides who may work on what, for how long, with which
            credentials, and what evidence a change needs before it integrates.
          </p>
        </div>
      </section>

      <section id="how">
        <h2>What it guarantees</h2>
        <div className="grid">
          {PILLARS.map(([title, text], i) => (
            <article key={title} className="card">
              <h3>
                <span className="pillar" style={{ background: `var(${COLORS[i % COLORS.length]})` }} />
                {title}
              </h3>
              <p>{text}</p>
            </article>
          ))}
        </div>
        <p className="note">
          <strong>Why epochs?</strong> Each claim of a task raises its lease epoch. A worker that
          lost its lease still holds the old number, so the API refuses its writes with{" "}
          <code>STALE_LEASE</code> instead of letting it overwrite newer work.
        </p>
      </section>

      <section id="flow">
        <h2>The way it works</h2>
        <p className="muted">
          One task from queue to merge. Press a step, pause, or simulate a worker that stalls to see
          why lease epochs matter.
        </p>
        <Lifecycle />
      </section>

      <section id="architecture">
        <h2>Architecture</h2>
        <p className="muted">
          PostgreSQL is the authority; events fan out over NATS JetStream; services never read each
          other&apos;s databases. Hover a box to follow what it talks to.
        </p>
        <Architecture />
      </section>

      <section id="console">
        <h2>Try the console</h2>
        <p className="muted">
          This is the real web console, running on fake data in your browser. A pretend agent claims
          the tasks you create, proposes changes, and waits for your review. Nothing leaves the page.
        </p>
        <ConsoleFrame />
      </section>

      <footer>
        <p>Magentos · Rust, PostgreSQL, NATS JetStream, Git · demo data is fictional</p>
      </footer>
    </main>
  );
}
