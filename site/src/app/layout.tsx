import type { Metadata } from "next";
import "./globals.css";
import { SiteHeader } from "@/components/site-header";
import { SiteFooter } from "@/components/site-footer";

export const metadata: Metadata = {
  title: "Metanoia — Greek Bible Study (LXX + GNT)",
  description:
    "Read the Septuagint and Greek New Testament alongside English translations. Explore study tools, downloads and developer guides.",
  metadataBase: new URL("https://4cecoder.github.io/metanoia"),
  openGraph: {
    title: "Metanoia — Septuagint-first Bible Study",
    description:
      "LXX + GNT as primary roots. Compare Greek and English passages.",
    type: "website",
  },
};

export default function RootLayout({
  children,
}: {
  children: React.ReactNode;
}) {
  return (
    <html lang="en" data-ui-theme="tokyo">
      <body className="min-h-screen bg-background text-foreground antialiased">
        <SiteHeader />
        <main className="mx-auto max-w-6xl px-5 py-10 sm:px-6 lg:px-8">
          {children}
        </main>
        <SiteFooter />
      </body>
    </html>
  );
}
