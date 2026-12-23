import { useEffect, useState } from "react";
import { source } from "@/data/source";
import type { SpotHit } from "@/model";

const SEARCH_DEBOUNCE_MS = 300;
const SEARCH_MIN_CHARS = 2;

/** Server token search, debounced; spot tokens aren't listed until picked. */
export function useSpotHits(query: string): SpotHit[] {
  const [hits, setHits] = useState<SpotHit[]>([]);
  useEffect(() => {
    const q = query.trim();
    if (q.length < SEARCH_MIN_CHARS) return setHits([]);
    let alive = true;
    const timer = setTimeout(() => {
      source.spotSearch(q).then(
        (next) => alive && setHits(next),
        () => alive && setHits([]),
      );
    }, SEARCH_DEBOUNCE_MS);
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  }, [query]);
  return hits;
}
