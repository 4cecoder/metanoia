import type { MetadataRoute } from "next";
import { readdirSync } from "node:fs";
import { dirname, sep } from "node:path";

export const dynamic = "force-static";
export default function sitemap(): MetadataRoute.Sitemap {
  return readdirSync("src/app", { recursive: true, encoding: "utf8" })
    .filter((file) => file.endsWith("page.tsx"))
    .map((file) => {
      const folder = dirname(file).split(sep).join("/");
      return {
        url: new URL(folder + "/", "https://4cecoder.github.io/metanoia/").href,
      };
    });
}
