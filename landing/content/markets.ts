/** A coin (token logo in /public/tokens) or an event category (badge colour and icon path). */
export type Market = { name: string; tag?: string } & ({ logo: string } | { color: string; glyph: string });

export const MARKETS: Market[] = [
  { name: "SOL", logo: "/tokens/sol.png", tag: "Perp" },
  { name: "BTC", logo: "/tokens/btc.png", tag: "Perp" },
  { name: "ETH", logo: "/tokens/eth.png" },
  { name: "HYPE", logo: "/tokens/hype.jpg", tag: "Perp" },
  { name: "JUP", logo: "/tokens/jup.png" },
  { name: "BONK", logo: "/tokens/bonk.jpg" },
  { name: "WIF", logo: "/tokens/wif.jpg" },
  { name: "XRP", logo: "/tokens/xrp.png" },
  { name: "DOGE", logo: "/tokens/doge.png" },
  { name: "SUI", logo: "/tokens/sui.png" },
  { name: "AVAX", logo: "/tokens/avax.png" },
  { name: "LINK", logo: "/tokens/link.png" },
  { name: "Elections", color: "#ef4444", glyph: "M6 9h12v9H6zM9 9V5h6v4M10 7h4" },
  {
    name: "Sports",
    color: "#22c55e",
    glyph: "M12 4a8 8 0 1 0 0 16a8 8 0 1 0 0-16M12 8l3.5 2.5-1.3 4h-4.4l-1.3-4zM4.5 10l4 .5M19.5 10l-4 .5M12 4v4M9.5 19l1-4.5M14.5 19l-1-4.5",
  },
  { name: "Crypto prices", color: "#3b82f6", glyph: "M4 18l5-6 4 3 7-9M15 6h5v5" },
];
