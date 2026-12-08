import { VENUES } from "./venues";

export type Link = { label: string; href: string; external?: boolean };

export const SITE_URL = "https://desk.kimia.live";

export const X_URL = "https://x.com/KimiaProtocol";

export const NAV_LINKS: Link[] = [
  { label: "Venues", href: "#venues" },
  { label: "Security", href: "#security" },
  { label: "Notes", href: "#notes" },
];

export const FOOTER_COLUMNS: { title: string; links: Link[] }[] = [
  {
    title: "Venues",
    links: [
      { label: "Pacifica", href: VENUES.pacifica.url, external: true },
      { label: "Phoenix", href: VENUES.phoenix.url, external: true },
      { label: "Jupiter Predict", href: VENUES.jupiter.url, external: true },
    ],
  },
  {
    title: "Resources",
    links: [
      { label: "Docs", href: "#" },
      { label: "Changelog", href: "#" },
    ],
  },
  {
    title: "Legal",
    links: [
      { label: "Terms of Use", href: "#" },
      { label: "Privacy Policy", href: "#" },
      { label: "Risk Disclosure", href: "#" },
    ],
  },
];
