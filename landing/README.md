# Kimia Desk landing

The marketing page for Kimia Desk, served at `/` and deployed to https://desk.kimia.live. Next.js App Router, CSS Modules, Lenis.

```sh
bun install
bun run dev    # http://localhost:3000
bun run build
bun run lint
```

- `app/`: root layout (fonts), the page (metadata and the sections in order), icons
- `components/sections/`: one file per page section, in page order
- `components/layout/`: navbar, footer, smooth scrolling
- `components/art/`: coded SVG artwork (seeded, so server and client render the same)
- `components/ui/`: small shared pieces (hatch divider, venue link, brand)
- `content/`: copy and data (markets, notes, stories, coins, venues, links)
- `styles/shared.module.css`: page variables and shared classes (section, headings, buttons)

Each component has its CSS Module next to it, including its responsive rules.
