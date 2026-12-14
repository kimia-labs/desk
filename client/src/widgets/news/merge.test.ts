import { expect, test } from "bun:test";
import type { NewsItem } from "@/model";
import { mergeNews } from "./merge";

const item = (id: string, title: string, url: string, publishedAt: number): NewsItem => ({ id, source: id, title, url, coins: [], publishedAt });

test("merges RSS and CoinGecko, dedupes by url or title, newest first", () => {
  const rss = [item("rss-a", "SOL hits $300", "https://x.com/a?utm=1", 1), item("rss-b", "BTC flat", "https://x.com/b", 3)];
  const cg = [
    item("cg-a", "Other headline", "https://x.com/a/", 9),
    item("cg-b", "btc flat!", "https://y.com/b", 8),
    item("cg-c", "ETH up", "https://y.com/c", 2),
  ];
  expect(mergeNews(rss, cg).map((n) => n.id)).toEqual(["rss-b", "cg-c", "rss-a"]);
});
