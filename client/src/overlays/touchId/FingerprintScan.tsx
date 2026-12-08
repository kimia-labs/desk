import { AnimatePresence, motion } from "motion/react";
import { IconCheck, IconFingerprint, IconX } from "@tabler/icons-react";
import { cn } from "@/lib/utils";

export type ScanState = "scanning" | "success" | "failed";

const SIZE = 96;
const STROKE = 3;
const RADIUS = (SIZE - STROKE) / 2;
const CIRCUMFERENCE = 2 * Math.PI * RADIUS;
const SWEEP_ARC = CIRCUMFERENCE * 0.28;

const RING_COLOR: Record<ScanState, string> = {
  scanning: "text-up",
  success: "text-pos",
  failed: "text-neg",
};

/** Touch ID visual: a ring sweeps while scanning, fills and pops a check on success, shakes on failure. */
export function FingerprintScan({ state }: { state: ScanState }) {
  return (
    <motion.div
      className="relative grid place-items-center"
      style={{ width: SIZE, height: SIZE }}
      animate={state === "failed" ? { x: [0, -8, 8, -6, 6, -3, 0] } : { x: 0 }}
      transition={{ duration: 0.45 }}
    >
      <ScanRing state={state} />
      <Glow state={state} />
      <AnimatePresence mode="popLayout" initial={false}>
        <motion.span
          key={state}
          className={cn("relative grid place-items-center", RING_COLOR[state])}
          initial={{ scale: 0.4, opacity: 0, rotate: -30 }}
          animate={{ scale: 1, opacity: 1, rotate: 0 }}
          exit={{ scale: 0.4, opacity: 0 }}
          transition={{ type: "spring", stiffness: 420, damping: 22 }}
        >
          <StateIcon state={state} />
        </motion.span>
      </AnimatePresence>
    </motion.div>
  );
}

function StateIcon({ state }: { state: ScanState }) {
  if (state === "success") return <IconCheck aria-hidden className="h-11 w-11" stroke={2.5} />;
  if (state === "failed") return <IconX aria-hidden className="h-11 w-11" stroke={2.5} />;
  return <ScanningFingerprint />;
}

/** Fingerprint with a light band moving top to bottom, like a sensor read. */
function ScanningFingerprint() {
  return (
    <span className="relative block h-12 w-12 overflow-hidden">
      <IconFingerprint aria-hidden className="h-12 w-12 opacity-70" stroke={1.5} />
      <motion.span
        aria-hidden
        className="absolute inset-x-0 h-3 bg-gradient-to-b from-transparent via-up/60 to-transparent"
        animate={{ top: ["-25%", "100%"] }}
        transition={{ duration: 1.1, repeat: Infinity, ease: "easeInOut" }}
      />
    </span>
  );
}

function ScanRing({ state }: { state: ScanState }) {
  const isScanning = state === "scanning";
  return (
    <svg aria-hidden width={SIZE} height={SIZE} className={cn("absolute inset-0 -rotate-90", RING_COLOR[state])}>
      <circle cx={SIZE / 2} cy={SIZE / 2} r={RADIUS} fill="none" strokeWidth={STROKE} className="stroke-line" />
      <motion.circle
        cx={SIZE / 2}
        cy={SIZE / 2}
        r={RADIUS}
        fill="none"
        stroke="currentColor"
        strokeWidth={STROKE}
        strokeLinecap="round"
        strokeDasharray={isScanning ? `${SWEEP_ARC} ${CIRCUMFERENCE}` : `${CIRCUMFERENCE} ${CIRCUMFERENCE}`}
        style={{ originX: "50%", originY: "50%" }}
        animate={isScanning ? { rotate: 360 } : { rotate: 0 }}
        transition={isScanning ? { duration: 1.2, repeat: Infinity, ease: "linear" } : { duration: 0.3 }}
      />
    </svg>
  );
}

/** Soft burst behind the icon on success. */
function Glow({ state }: { state: ScanState }) {
  return (
    <AnimatePresence>
      {state === "success" && (
        <motion.span
          aria-hidden
          className="absolute inset-0 rounded-full bg-pos/25"
          initial={{ scale: 0.6, opacity: 0.9 }}
          animate={{ scale: 1.6, opacity: 0 }}
          exit={{ opacity: 0 }}
          transition={{ duration: 0.6, ease: "easeOut" }}
        />
      )}
    </AnimatePresence>
  );
}
