export type Venue = { name: string; logo: string; url?: string };

export const VENUES = {
  pacifica: { name: "Pacifica", logo: "/venues/pacifica.png", url: "https://pacifica.fi" },
  phoenix: { name: "Phoenix", logo: "/venues/phoenix.png", url: "https://phoenix.trade" },
  jupiter: { name: "Jupiter", logo: "/venues/jupiter.svg", url: "https://jup.ag" },
  solana: { name: "Solana", logo: "/venues/solana.png" },
  helius: { name: "Helius", logo: "/venues/helius.png" },
} satisfies Record<string, Venue>;
