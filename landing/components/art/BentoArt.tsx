import { VENUES } from "@/content/venues";

// Art for the three bento cells, drawn in each cell's own pixel space; the cell places it via className.

/** Unit vector along an iso edge, as an SVG matrix that lays text flat on that face. */
const onFace = (dx: number, dy: number, x: number, y: number) => {
  const l = Math.hypot(dx, dy);
  return `matrix(${dx / l} ${dy / l} 0 1 ${x} ${y})`;
};

/** The three venue books as frosted layers inked over the field. */
export function VenueStack({ className }: { className: string }) {
  const cx = 254;
  const hw = 172; // half width of a layer
  const hh = 98; // half height of a layer
  const th = 44; // layer thickness
  const layers = [
    { cy: 300, label: "JUPITER", logo: VENUES.jupiter.logo },
    { cy: 250, label: "PHOENIX", logo: VENUES.phoenix.logo },
    { cy: 200, label: "PACIFICA", logo: VENUES.pacifica.logo },
  ];
  return (
    <svg
      viewBox="0 0 508 420"
      className={className}
      aria-hidden
    >
      <defs>
        {/* dot screen, like the dotted Solana mark in the markets section */}
        <pattern
          id="stack-dots"
          width="4"
          height="4"
          patternUnits="userSpaceOnUse"
        >
          <circle cx="2" cy="2" r="0.75" fill="#fff" />
        </pattern>
        {/* logos in plain ink: brightness becomes opacity, so dark logo backgrounds drop out */}
        <filter id="logo-mono">
          <feColorMatrix
            type="matrix"
            values="0 0 0 0 0.07  0 0 0 0 0.07  0 0 0 0 0.07  0.6 1.2 0.4 0 0"
          />
        </filter>
        <mask
          id="stack-dot-mask"
          maskUnits="userSpaceOnUse"
          x="0"
          y="0"
          width="508"
          height="420"
        >
          <rect width="508" height="420" fill="url(#stack-dots)" />
        </mask>
      </defs>
      <g mask="url(#stack-dot-mask)" opacity="0.75">
        {layers.map(({ cy, label }, i) => {
          const top = `M${cx},${cy - hh} L${cx + hw},${cy} L${cx},${cy + hh} L${cx - hw},${cy} Z`;
          const left = `M${cx - hw},${cy} L${cx},${cy + hh} L${cx},${cy + hh + th} L${cx - hw},${cy + th} Z`;
          const right = `M${cx},${cy + hh} L${cx + hw},${cy} L${cx + hw},${cy + th} L${cx},${cy + hh + th} Z`;
          return (
            <g key={label} strokeLinejoin="round">
              <path
                d={left}
                fill="rgba(17,17,17,0.35)"
                stroke="#181818"
                strokeWidth="5"
              />
              <path
                d={right}
                fill="rgba(17,17,17,0.55)"
                stroke="#181818"
                strokeWidth="5"
              />
              <path
                d={top}
                fill={`rgba(17,17,17,${0.8 + i * 0.1})`}
                stroke="#181818"
                strokeWidth="5"
              />
              {/* inner bevel on the top face */}
              <path
                d={`M${cx},${cy - hh + 22} L${cx + hw - 38},${cy} L${cx},${cy + hh - 22} L${cx - hw + 38},${cy} Z`}
                fill="rgba(17,17,17,0.35)"
                stroke="rgba(11,11,11,0.3)"
                strokeWidth="4"
              />
              {[
                [cx, cy - hh + 8],
                [cx + hw - 14, cy],
                [cx - hw + 14, cy],
                [cx, cy + hh - 8],
                [cx - hw, cy + th - 8],
                [cx + hw, cy + th - 8],
                [cx, cy + hh + th - 10],
              ].map(([x, y]) => (
                <circle key={`${x}-${y}`} cx={x} cy={y} r="6" fill="#111" />
              ))}
            </g>
          );
        })}
      </g>
      {/* crisp edges over the dots so each layer's shape reads clearly */}
      <g
        fill="none"
        stroke="rgba(17,17,17,0.4)"
        strokeWidth="1.2"
        strokeLinejoin="round"
      >
        {layers.map(({ cy, label }) => (
          <g key={label}>
            <path
              d={`M${cx},${cy - hh} L${cx + hw},${cy} L${cx},${cy + hh} L${cx - hw},${cy} Z`}
            />
            <path
              d={`M${cx - hw},${cy} V${cy + th} L${cx},${cy + hh + th} L${cx + hw},${cy + th} V${cy} M${cx},${cy + hh} V${cy + hh + th}`}
            />
          </g>
        ))}
      </g>
      {/* venue logos in white, laid flat on each layer's right face */}
      {layers.map(({ cy, label, logo }) => (
        <image
          key={label}
          href={logo}
          transform={onFace(hw, -hh, cx + 70, cy + hh - 3)}
          x="0"
          y="-24"
          width="24"
          height="24"
          filter="url(#logo-mono)"
          opacity="0.5"
        />
      ))}
      {/* chevrons streaming into the stack on the bottom layer's left face */}
      <text
        transform={onFace(hw, hh, cx - hw + 22, 300 + th - 2)}
        fontFamily="var(--font-mono), monospace"
        fontSize="20"
        fontWeight="700"
        letterSpacing="4"
        fill="#111"
      >
        {"› › › › › › ›"}
      </text>
    </svg>
  );
}

/** Dot-screen mask and white-logo filter shared by the bento art, matching the Low latency stack. */
function DotDefs({ id, w, h }: { id: string; w: number; h: number }) {
  return (
    <defs>
      <pattern
        id={`${id}-dots`}
        width="4"
        height="4"
        patternUnits="userSpaceOnUse"
      >
        <circle cx="2" cy="2" r="0.75" fill="#fff" />
      </pattern>
      <mask
        id={`${id}-mask`}
        maskUnits="userSpaceOnUse"
        x="0"
        y="0"
        width={w}
        height={h}
      >
        <rect width={w} height={h} fill={`url(#${id}-dots)`} />
      </mask>
      <filter id={`${id}-mono`}>
        <feColorMatrix
          type="matrix"
          values="0 0 0 0 1  0 0 0 0 1  0 0 0 0 1  0.6 1.2 0.4 0 0"
        />
      </filter>
    </defs>
  );
}

const EDGE = "rgba(255,255,255,0.4)";

export function OrderPanels({ className }: { className: string }) {
  const panels = [
    { x: 380, y: 70, tab: "order.filled" },
    { x: 322, y: 91, tab: "order.sent" },
    { x: 264, y: 113, tab: "order.pending" },
  ];
  const at = (x: number, y: number) => `matrix(1 0.42 0 1 ${x} ${y})`;
  return (
    <svg viewBox="0 0 508 280" className={className} aria-hidden>
      <DotDefs id="orders" w={508} h={280} />
      {panels.map(({ x, y, tab }, i) => (
        <g key={tab}>
          {/* dotted faces; the solid base keeps the panels behind from showing through */}
          <g transform={at(x, y)}>
            <rect
              x="0"
              y="22"
              width="180"
              height="240"
              fill="#181818"
              fillOpacity="0.35"
            />
          </g>
          <g mask="url(#orders-mask)" opacity="0.6">
            <g transform={at(x, y)}>
              <rect
                x="0"
                y="22"
                width="180"
                height="240"
                fill="rgba(255,255,255,0.45)"
              />
              <rect
                x="0"
                y="0"
                width="92"
                height="22"
                fill="rgba(255,255,255,0.9)"
              />
              {i === 2 &&
                [0, 1, 2, 3, 4, 5].map((r) => (
                  <rect
                    key={r}
                    x="12"
                    y={40 + r * 20}
                    width={r % 2 ? 110 : 150}
                    height="9"
                    fill="#fff"
                  />
                ))}
            </g>
          </g>
          {/* crisp edges and tab label */}
          <g transform={at(x, y)} fill="none" stroke={EDGE} strokeWidth="1">
            <rect x="0" y="22" width="180" height="240" />
            <rect x="0" y="0" width="92" height="22" />
            <text
              x="8"
              y="15"
              fontFamily="var(--font-mono), monospace"
              fontSize="10"
              fill="#fff"
              stroke="none"
            >
              {tab}
            </text>
          </g>
        </g>
      ))}
    </svg>
  );
}

export function VenueHexes({ className }: { className: string }) {
  const marks = [VENUES.phoenix.logo, VENUES.jupiter.logo, VENUES.solana.logo];
  const tiles: { x: number; y: number; k: number }[] = [];
  const rows = [6, 5, 4, 3];
  rows.forEach((n, r) => {
    for (let k = 0; k < n; k++)
      tiles.push({ x: 482 - k * 57, y: 70 + r * 80 + k * 40, k: k + r });
  });
  tiles.sort((a, b) => a.y - b.y);
  return (
    <svg viewBox="0 0 508 280" className={className} aria-hidden>
      <DotDefs id="hexes" w={508} h={280} />
      {tiles.map(({ x, y, k }) => {
        const top = `M${x - 33},${y} L${x - 16},${y - 19} L${x + 16},${y - 19} L${x + 33},${y} L${x + 16},${y + 19} L${x - 16},${y + 19} Z`;
        const side = `M${x - 33},${y} L${x - 16},${y + 19} L${x + 16},${y + 19} L${x + 33},${y} L${x + 33},${y + 12} L${x + 16},${y + 31} L${x - 16},${y + 31} L${x - 33},${y + 12} Z`;
        return (
          <g key={`${x}-${y}`} strokeLinejoin="round">
            <g mask="url(#hexes-mask)" opacity="0.6">
              <path d={side} fill="rgba(255,255,255,0.4)" />
              <path d={top} fill="rgba(255,255,255,0.9)" />
            </g>
            <path d={side} fill="none" stroke={EDGE} strokeWidth="1" />
            <path d={top} fill="none" stroke={EDGE} strokeWidth="1" />
            <image
              href={marks[k % marks.length]}
              x={x - 10}
              y={y - 10}
              width="20"
              height="20"
              filter="url(#hexes-mono)"
              opacity="0.5"
            />
          </g>
        );
      })}
    </svg>
  );
}
