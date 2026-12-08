import { useSettings } from "@/store/settings";

/** Favorite row keys (market ids, or "merged:{symbol}"), persisted in settings. */
export function useFavorites() {
  const favorites = useSettings((s) => s.favoriteMarkets);
  const toggle = (key: string) => {
    const current = useSettings.getState().favoriteMarkets;
    const next = current.includes(key) ? current.filter((k) => k !== key) : [...current, key];
    useSettings.getState().set({ favoriteMarkets: next });
  };
  return { favorites, toggle };
}
