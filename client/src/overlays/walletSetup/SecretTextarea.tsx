import { useId, useState } from "react";
import { IconEye, IconEyeOff } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { cn } from "@/lib/utils";

type Props = { label: string; value: string; onChange: (value: string) => void };

/** Masked by default; the value only ever lives in the parent's component state. */
export function SecretTextarea({ label, value, onChange }: Props) {
  const id = useId();
  const [isShown, setIsShown] = useState(false);
  return (
    <div className="flex flex-col gap-2">
      <div className="flex items-center justify-between">
        <label htmlFor={id} className="text-[12px] text-muted-foreground">
          {label}
        </label>
        <Button type="button" variant="ghost" size="sm" onClick={() => setIsShown(!isShown)} aria-pressed={isShown}>
          {isShown ? <IconEyeOff aria-hidden /> : <IconEye aria-hidden />}
          {isShown ? "Hide" : "Show"}
        </Button>
      </div>
      <Textarea
        id={id}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        autoComplete="off"
        autoCorrect="off"
        autoCapitalize="off"
        spellCheck={false}
        data-1p-ignore
        className={cn("min-h-20 field-sizing-fixed font-mono text-[12px] break-all", !isShown && "[-webkit-text-security:disc]")}
      />
    </div>
  );
}
