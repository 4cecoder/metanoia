import Link from "next/link";
import type { ReactNode } from "react";

export const repository = "https://github.com/4cecoder/metanoia";
export const contentArchive =
  repository + "/releases/download/2026.12.31.6/metanoia-content-2026.12.31.6.zip";

export function Guide({
  title,
  intro,
  children,
}: {
  title: string;
  intro: string;
  children: ReactNode;
}) {
  return (
    <article className="mx-auto max-w-3xl space-y-9 leading-7 [overflow-wrap:anywhere]">
      <div className="space-y-4 border-b pb-7">
        <Link
          className="text-sm font-medium text-primary hover:underline"
          href="/docs"
        >
          ← All guides
        </Link>
        <h1 className="text-4xl font-semibold tracking-tight sm:text-5xl">
          {title}
        </h1>
        <p className="text-lg leading-8 text-muted-foreground">{intro}</p>
      </div>
      {children}
    </article>
  );
}

export function Topic({
  title,
  children,
  id,
}: {
  title: string;
  children: ReactNode;
  id?: string;
}) {
  return (
    <section
      id={id}
      className="scroll-mt-28 space-y-3 [&_a]:text-primary [&_a]:underline [&_a]:underline-offset-4"
    >
      <h2 className="text-2xl font-semibold tracking-tight">{title}</h2>
      {children}
    </section>
  );
}

export function Commands({ children }: { children: string }) {
  return (
    <pre className="overflow-x-auto rounded-xl border bg-card p-5 text-sm leading-7">
      <code>{children}</code>
    </pre>
  );
}
