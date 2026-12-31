"use client";
import Link from "next/link";
import { useState } from "react";
import { BookOpen, Moon, Sun, Github } from "lucide-react";

export function SiteHeader() {
  const [light, setLight] = useState(false);
  function toggleTheme() {
    document.documentElement.dataset.uiTheme = light ? "tokyo" : "neutral";
    setLight(!light);
  }
  return (
    <header className="border-b">
      <div className="mx-auto flex max-w-6xl flex-wrap items-center gap-5 px-5 py-5 sm:px-6 lg:px-8">
        <Link href="/" className="flex items-center gap-3 font-serif text-3xl">
          <BookOpen className="text-primary" />
          Metanoia
        </Link>
        <nav className="order-last flex w-full justify-between gap-5 text-sm sm:order-none sm:ml-auto sm:w-auto sm:gap-8">
          <Link href="/learn">Reading guide</Link>
          <Link href="/history">History</Link>
          <Link href="/docs">Docs</Link>
          <Link href="/onboarding">Get started</Link>
        </nav>
        <div className="ml-auto flex items-center gap-5 sm:ml-3 sm:border-l sm:pl-6">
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
