// Small coded line illustrations for the three security cards.
const LINE = "rgba(255,255,255,0.55)";
const FAINT = "rgba(255,255,255,0.14)";

/** Isometric chip: the Secure Enclave. */
export function Chip() {
  const iso = (x: number, y: number) => [110 + (x - y) * 0.87, 70 + (x + y) * 0.5];
  const quad = (x0: number, y0: number, x1: number, y1: number, lift = 0) =>
    [iso(x0, y0), iso(x1, y0), iso(x1, y1), iso(x0, y1)].map(([x, y]) => `${x.toFixed(1)},${(y - lift).toFixed(1)}`).join(" ");
  const pins = [-24, -12, 0, 12, 24];
  return (
    <svg viewBox="0 0 220 150" aria-hidden>
      {/* board grid */}
      {[-60, -40, -20, 0, 20, 40, 60].map((v) => (
        <g key={v} stroke={FAINT}>
          <line x1={iso(v, -60)[0]} y1={iso(v, -60)[1] + 10} x2={iso(v, 60)[0]} y2={iso(v, 60)[1] + 10} />
          <line x1={iso(-60, v)[0]} y1={iso(-60, v)[1] + 10} x2={iso(60, v)[0]} y2={iso(60, v)[1] + 10} />
        </g>
      ))}
      {/* pins on the two front edges */}
      {pins.map((p) => (
        <g key={p} stroke={LINE} strokeWidth="1.2">
          <line x1={iso(36, p)[0]} y1={iso(36, p)[1]} x2={iso(46, p)[0]} y2={iso(46, p)[1]} />
          <line x1={iso(p, 36)[0]} y1={iso(p, 36)[1]} x2={iso(p, 46)[0]} y2={iso(p, 46)[1]} />
        </g>
      ))}
      <polygon points={quad(-36, -36, 36, 36)} fill="#181818" stroke={LINE} strokeWidth="1.2" />
      <polygon points={quad(-36, -36, 36, 36, 10)} fill="#1e1e1e" stroke={LINE} strokeWidth="1.2" />
      <polygon points={quad(-28, -28, 28, 28, 10)} fill="#2a2a2a" stroke={LINE} strokeWidth="1.2" />
      {/* Solana mark laid flat on the chip core: logo plane 100 x 80, scaled into chip units */}
      {[
        [[22, 0], [100, 0], [78, 20], [0, 20]],
        [[0, 30], [78, 30], [100, 50], [22, 50]],
        [[22, 60], [100, 60], [78, 80], [0, 80]],
      ].map((bar, i) => (
        <polygon
          key={i}
          points={bar
            .map(([lx, ly]) => iso((lx - 50) * 0.46, (ly - 40) * 0.46))
            .map(([x, y]) => `${x.toFixed(1)},${(y - 10).toFixed(1)}`)
            .join(" ")}
          fill="#fff"
        />
      ))}
      {/* side walls of the chip */}
      <polyline points={[iso(-36, 36), iso(36, 36), iso(36, -36)].map(([x, y]) => `${x},${y}`).join(" ")} fill="none" stroke={LINE} strokeWidth="1.2" />
      {[iso(-36, 36), iso(36, 36), iso(36, -36)].map(([x, y]) => (
        <line key={x} x1={x} y1={y} x2={x} y2={y - 10} stroke={LINE} strokeWidth="1.2" />
      ))}
    </svg>
  );
}

/** Fingerprint inside a timer ring: the Touch ID session. */
export function Fingerprint() {
  return (
    <svg viewBox="0 0 220 150" aria-hidden>
      <circle cx="110" cy="75" r="62" fill="none" stroke={FAINT} strokeWidth="6" />
      {/* the window, about a quarter of the ring */}
      <circle cx="110" cy="75" r="62" fill="none" stroke="#fff" strokeWidth="6" strokeLinecap="round" strokeDasharray="97 400" transform="rotate(-90 110 75)" />
      <g fill="none" stroke={LINE} strokeWidth="2" strokeLinecap="round">
        {[12, 20, 28, 36].map((r, i) => (
          <path key={r} d={`M${110 - r},${88 - i} A${r} ${r + 6} 0 0 1 ${110 + r},${88 - i}`} />
        ))}
        <path d="M110,70 L110,100" />
        <path d="M98,90 Q98,110 106,116" />
        <path d="M122,90 Q122,106 116,114" />
      </g>
    </svg>
  );
}

/** Round vault door with a key sealed inside: keys never leave the Mac. */
export function Vault() {
  const cx = 110;
  const cy = 75;
  const bolts = Array.from({ length: 12 }, (_, i) => (i * Math.PI) / 6);
  return (
    <svg viewBox="0 0 220 150" aria-hidden>
      {/* door frame and door */}
      <circle cx={cx} cy={cy} r="66" fill="none" stroke={FAINT} strokeWidth="6" />
      <circle cx={cx} cy={cy} r="56" fill="#1e1e1e" stroke={LINE} strokeWidth="1.4" />
      <circle cx={cx} cy={cy} r="44" fill="none" stroke={FAINT} />
      {bolts.map((t) => (
        <circle key={t} cx={cx + Math.cos(t) * 50} cy={cy + Math.sin(t) * 50} r="2.4" fill={LINE} />
      ))}
      {/* key inside the inner ring */}
      <g fill="none" stroke="#fff" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round">
        <circle cx={cx - 14} cy={cy} r="9" />
        <path d={`M${cx - 5},${cy} H${cx + 24} M${cx + 14},${cy} v7 M${cx + 21},${cy} v5`} />
      </g>
    </svg>
  );
}
