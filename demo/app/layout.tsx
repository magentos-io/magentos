import type { Metadata } from "next";
import type { ReactNode } from "react";
import { SiteFooter } from "~/components/SiteFooter";
import { SiteHeader } from "~/components/SiteHeader";
import "./globals.css";

export const metadata: Metadata = {
  title: "Magentos: a control plane for AI coding agents",
  description:
    "Tasks, leases, isolated execution, evidence, and policy-controlled Git integration for AI coding agents. Interactive demo on fake data.",
};

export default function RootLayout({ children }: { children: ReactNode }) {
  return (
    <html lang="en">
      <body>
        <SiteHeader />
        {children}
        <SiteFooter />
      </body>
    </html>
  );
}
