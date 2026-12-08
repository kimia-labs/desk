import { useEffect, useRef, useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { toErrorDto } from "@/data/source";
import { authErrorText, authFailure } from "@/lib/walletAuth";
import { FingerprintScan, type ScanState } from "./FingerprintScan";

/** How long the success / failure frame stays before the dialog closes. */
const RESULT_HOLD_MS = 650;

type Method = "touch_id" | "password";

type Props = {
  /** try Touch ID first; the password stays one click away */
  canUseTouchId: boolean;
  /** omit password = Touch ID; rejects with the signer's ErrorDto */
  run: (password?: string) => Promise<void>;
  /** true after `run` succeeded; false on cancel */
  onDone: (ok: boolean) => void;
  submitLabel: string;
};

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

/**
 * Body of the unlock / confirm dialogs. Mount it only while the dialog is open so the password
 * never outlives one attempt. "wrong password" stays inline, "cancelled" closes quietly,
 * "password required" (Touch ID off) switches to the password field.
 */
export function AuthPrompt({ canUseTouchId, run, onDone, submitLabel }: Props) {
  const [method, setMethod] = useState<Method>(canUseTouchId ? "touch_id" : "password");
  const [scan, setScan] = useState<ScanState>("scanning");
  const [password, setPassword] = useState("");
  const [error, setError] = useState<string>();
  const [isBusy, setBusy] = useState(false);
  // a newer attempt (or cancel) makes older results stale: a Touch ID prompt can't be withdrawn
  const attemptId = useRef(0);

  const attempt = async (secret?: string) => {
    const id = ++attemptId.current;
    setBusy(true);
    setError(undefined);
    try {
      await run(secret);
    } catch (e) {
      if (id === attemptId.current) handleFailure(toErrorDto(e).message, secret === undefined);
      return;
    }
    if (id !== attemptId.current) return;
    if (secret === undefined) {
      setScan("success");
      await wait(RESULT_HOLD_MS);
    }
    onDone(true);
  };

  const handleFailure = (message: string, wasTouchId: boolean) => {
    setBusy(false);
    setPassword("");
    const failure = authFailure(message);
    if (failure === "cancelled") return finish(false);
    if (wasTouchId) setMethod("password");
    if (failure !== "password_required") setError(authErrorText(message));
  };

  const finish = (ok: boolean) => {
    attemptId.current++;
    onDone(ok);
  };

  const switchToPassword = () => {
    attemptId.current++;
    setBusy(false);
    setMethod("password");
  };

  const switchToTouchId = () => {
    setScan("scanning");
    setMethod("touch_id");
    void attempt();
  };

  // ref, not effect cleanup: StrictMode re-runs effects and must not fire a second native prompt
  const hasStarted = useRef(false);
  useEffect(() => {
    if (hasStarted.current || !canUseTouchId) return;
    hasStarted.current = true;
    void attempt();
  }, []);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (password && !isBusy) void attempt(password);
  };

  if (method === "touch_id") {
    return (
      <div className="flex flex-col items-center gap-3">
        <FingerprintScan state={scan} />
        <p role="status" className="text-[11px] text-muted-foreground">
          {scan === "success" ? "Done" : "Touch the sensor"}
        </p>
        <div className="flex gap-2">
          <Button variant="ghost" size="sm" onClick={() => finish(false)} disabled={scan === "success"}>Cancel</Button>
          <Button variant="link" size="sm" onClick={switchToPassword} disabled={scan === "success"}>Use password instead</Button>
        </div>
      </div>
    );
  }

  return (
    <form onSubmit={submit} className="flex w-full flex-col gap-2 text-left">
      <Input
        type="password"
        autoComplete="current-password"
        autoFocus
        aria-label="Wallet password"
        placeholder="Wallet password"
        value={password}
        onChange={(e) => setPassword(e.target.value)}
        aria-invalid={error ? true : undefined}
        disabled={isBusy}
      />
      {error && (
        <p role="alert" className="text-[11px] text-neg">
          {error}
        </p>
      )}
      <div className="flex justify-end gap-2 pt-1">
        {canUseTouchId && (
          <Button type="button" variant="link" size="sm" className="mr-auto" onClick={switchToTouchId} disabled={isBusy}>
            Use Touch ID
          </Button>
        )}
        <Button type="button" variant="ghost" size="sm" onClick={() => finish(false)}>Cancel</Button>
        <Button type="submit" size="sm" disabled={!password || isBusy}>{isBusy ? "Checking…" : submitLabel}</Button>
      </div>
    </form>
  );
}
