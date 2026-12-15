import { ConsoleFrame } from "~/components/ConsoleFrame";

export const metadata = { title: "Magentos console (demo)" };

export default function ConsolePage() {
  return (
    <main className="full">
      <p className="badge console-badge">Demo data · nothing leaves your browser · reload to reset</p>
      <ConsoleFrame height="calc(100vh - 150px)" />
    </main>
  );
}
