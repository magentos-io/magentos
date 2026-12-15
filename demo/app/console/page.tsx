import Link from "next/link";
import { ConsoleFrame } from "~/components/ConsoleFrame";

export const metadata = { title: "Magentos console (demo)" };

export default function ConsolePage() {
  return (
    <main className="full">
      <header className="bar">
        <Link href="/">← Magentos</Link>
        <span className="badge">Demo data · nothing leaves your browser · reload to reset</span>
      </header>
      <ConsoleFrame height="calc(100vh - 150px)" />
    </main>
  );
}
