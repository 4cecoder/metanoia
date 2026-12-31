import type { Metadata } from "next";
import "./globals.css";
import { SiteHeader } from "@/components/site-header";
import { SiteFooter } from "@/components/site-footer";

export const metadata: Metadata = {
  icons: { icon: process.env.NEXT_PUBLIC_BASE_PATH + "/icon.svg" },
  title: "Metanoia — Greek Bible Study (LXX + GNT)",
  description:
    "Read the Greek New Testament alongside English, explore Brenton’s Septuagint, and learn Biblical Greek with guided lessons and Strong’s flashcards.",
  metadataBase: new URL("https://4cecoder.github.io/metanoia"),
  openGraph: {
    title: "Metanoia — Septuagint-first Bible Study",
    description:
      "Explore Bible study tools, parallel Greek and English passages, and free Biblical Greek lessons.",
    images: [
      {
        url: "https://4cecoder.github.io/metanoia/greek-lab.png",
        alt: "Metanoia Biblical Greek learning studio",
      },
    ],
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
