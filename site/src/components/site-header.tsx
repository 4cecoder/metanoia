"use client";
import Link from "next/link";
import { useState } from "react";
import Image from "next/image";
import { Moon, Sun, Github } from "lucide-react";

export function SiteHeader() {
  const [light, setLight] = useState(false);
  function toggleTheme() {
    document.documentElement.dataset.uiTheme = light ? "tokyo" : "neutral";
    setLight(!light);
  }
  return (
    <header className="border-b">
      <div className="mx-auto flex max-w-6xl flex-wrap items-center gap-5 px-5 py-5 sm:px-6 lg:px-8">
        <Link
          href="/"
          className="flex items-center gap-3 text-xl font-semibold tracking-tight"
        >
          <Image
            src={process.env.NEXT_PUBLIC_BASE_PATH + "/icon.svg"}
            alt=""
            width={32}
            height={32}
          />
          Metanoia
        </Link>
        <nav className="order-last flex w-full flex-wrap justify-between gap-3 text-sm md:order-none md:ml-auto md:w-auto md:gap-8">
          <Link href="/learn">Reading guide</Link>
          <Link href="/history">History</Link>
          <Link href="/docs">Docs</Link>
          <Link href="/onboarding">Get started</Link>
        </nav>
        <div className="ml-auto flex items-center gap-5 md:ml-3 md:border-l md:pl-6">
          <button aria-label="Toggle color theme" onClick={toggleTheme}>
            {light ? <Moon size={19} /> : <Sun size={19} />}
          </button>
          <a href="https://github.com/4cecoder/metanoia" aria-label="GitHub">
            <Github size={20} />
          </a>
        </div>
      </div>
    </header>
  );
}
