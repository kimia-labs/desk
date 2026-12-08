/** Solana mark (three slanted bars) drawn face-on as white slabs with grey depth down-right. */
export function SolanaMark({ width = 280 }: { width?: number }) {
  // Logo plane 100 x 80: top and bottom bars lean right, the middle one left.
  const bars = [
    [
      [22, 0],
      [100, 0],
      [78, 20],
      [0, 20],
    ],
    [
      [0, 30],
      [78, 30],
      [100, 50],
      [22, 50],
    ],
    [
      [22, 60],
      [100, 60],
      [78, 80],
      [0, 80],
    ],
  ];
  const k = 2.4;
  const o = [9, 11]; // extrusion offset in px
  const pts = (ps: number[][]) =>
    ps.map((q) => q.map((v) => v.toFixed(1)).join(",")).join(" ");
  return (
    <svg
      viewBox={`0 0 ${100 * k + o[0] + 4} ${80 * k + o[1] + 4}`}
      width={width}
      aria-hidden
    >
      <g
        transform="translate(2,2)"
        stroke="#1a1a1a"
        strokeWidth="1"
        strokeLinejoin="round"
      >
        {bars.map((bar, i) => {
          const face = bar.map(([x, y]) => [x * k, y * k]);
          const cx = face.reduce((m, p) => m + p[0], 0) / 4;
          const cy = face.reduce((m, p) => m + p[1], 0) / 4;
          // only sides whose outward normal faces the extrusion are visible
          const sides = face.flatMap((p, j) => {
            const q = face[(j + 1) % 4];
            let n = [q[1] - p[1], p[0] - q[0]];
            if (
              n[0] * ((p[0] + q[0]) / 2 - cx) +
                n[1] * ((p[1] + q[1]) / 2 - cy) <
              0
            )
              n = [-n[0], -n[1]];
            if (n[0] * o[0] + n[1] * o[1] <= 0) return [];
            const quad = [
              p,
              q,
              [q[0] + o[0], q[1] + o[1]],
              [p[0] + o[0], p[1] + o[1]],
            ];
            return [
              {
                quad,
                shade: Math.abs(n[1]) > Math.abs(n[0]) ? "#bdbdbd" : "#e5e5e5",
              },
            ];
          });
          return (
            <g key={i}>
              {sides.map((f, j) => (
                <polygon key={j} points={pts(f.quad)} fill={f.shade} />
              ))}
              <polygon points={pts(face)} fill="#ffffff" />
            </g>
          );
        })}
      </g>
    </svg>
  );
}
