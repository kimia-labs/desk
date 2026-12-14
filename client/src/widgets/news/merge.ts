import type { NewsItem } from "@/model";

const urlKey = (url: string) => url.split(/[?#]/)[0].replace(/\/+$/, "").toLowerCase();
const titleKey = (title: string) =>
  title
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, " ")
    .trim();

/** RSS and CoinGecko often carry the same story; keep the first by url or title, newest first. */
export function mergeNews(rss: NewsItem[], cg: NewsItem[]): NewsItem[] {
  const seen = new Set<string>();
  return [...rss, ...cg]
    .filter((n) => {
      const keys = [urlKey(n.url), titleKey(n.title)];
      if (keys.some((k) => seen.has(k))) return false;
      keys.forEach((k) => seen.add(k));
      return true;
    })
    .sort((a, b) => b.publishedAt - a.publishedAt);
}
