import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { claimPacificaBeta } from "@/lib/venueSetup";

/** Beta code entry, used by Settings → Venues and the ticket's setup CTA. */
export function PacificaBetaCode({ disabled }: { disabled?: boolean }) {
  const [code, setCode] = useState("");
  const [running, setRunning] = useState(false);
  const redeem = async () => {
    setRunning(true);
    if (await claimPacificaBeta(code)) setCode("");
    setRunning(false);
  };
  return (
    <form className="flex gap-1.5" onSubmit={(e) => { e.preventDefault(); void redeem(); }}>
      <Input value={code} onChange={(e) => setCode(e.target.value)} placeholder="Beta code" aria-label="Pacifica beta code" className="w-32" disabled={disabled || running} />
      <Button type="submit" variant="secondary" size="sm" disabled={disabled || running || !code.trim()}>
        Redeem
      </Button>
    </form>
  );
}
