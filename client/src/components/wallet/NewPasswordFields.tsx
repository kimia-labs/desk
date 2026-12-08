import { useId } from "react";
import { Input } from "@/components/ui/input";
import { cn } from "@/lib/utils";
import { STRENGTH_LABEL, passwordStrength, type Strength } from "@/lib/passwordStrength";

const BAR_TONE: Record<Strength, string> = { 0: "bg-neg", 1: "bg-neg", 2: "bg-warn", 3: "bg-pos", 4: "bg-pos" };
const BARS = [1, 2, 3, 4] as const;

type Props = {
  password: string;
  confirm: string;
  onPassword: (value: string) => void;
  onConfirm: (value: string) => void;
  /** shown under the confirm field once the user has typed in it */
  error?: string;
  autoFocus?: boolean;
};

/** New password + confirm with a strength meter. The meter only advises; any non-empty password is allowed. */
export function NewPasswordFields({ password, confirm, onPassword, onConfirm, error, autoFocus }: Props) {
  const id = useId();
  const strength = passwordStrength(password);
  const showError = Boolean(error) && confirm.length > 0;
  return (
    <div className="flex flex-col gap-2">
      <label htmlFor={`${id}-pw`} className="text-[12px] text-muted-foreground">
        Password
      </label>
      <Input
        id={`${id}-pw`}
        type="password"
        autoComplete="new-password"
        autoFocus={autoFocus}
        value={password}
        onChange={(e) => onPassword(e.target.value)}
        aria-describedby={`${id}-meter`}
      />
      <div id={`${id}-meter`} className="flex items-center gap-2" aria-live="polite">
        <div className="flex flex-1 gap-1" aria-hidden>
          {BARS.map((bar) => (
            <span key={bar} className={cn("h-1 flex-1 rounded-full", password && strength >= bar ? BAR_TONE[strength] : "bg-panel-2")} />
          ))}
        </div>
        <span className="w-20 text-right text-[11px] text-muted-foreground">
          {password && STRENGTH_LABEL[strength]}
        </span>
      </div>
      <label htmlFor={`${id}-confirm`} className="text-[12px] text-muted-foreground">
        Confirm password
      </label>
      <Input
        id={`${id}-confirm`}
        type="password"
        autoComplete="new-password"
        value={confirm}
        onChange={(e) => onConfirm(e.target.value)}
        aria-invalid={showError || undefined}
        aria-describedby={showError ? `${id}-error` : undefined}
      />
      {showError && (
        <p id={`${id}-error`} role="alert" className="text-[11px] text-neg">
          {error}
        </p>
      )}
    </div>
  );
}
