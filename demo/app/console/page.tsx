import { ConsoleFrame } from "~/components/ConsoleFrame";

export const metadata = { title: "Magentos console" };

export default function ConsolePage() {
  return (
    <main className="full">
      <p className="badge console-badge">Sample data · runs entirely in your browser · reload to reset</p>
      <ConsoleFrame height="calc(100vh - 150px)" />
    </main>
  );
}
