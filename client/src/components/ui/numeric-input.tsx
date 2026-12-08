import { useId, type ComponentProps } from "react";
import { Input } from "@/components/ui/input";
import { cleanNumeric, rangeError, type NumericRules } from "@/lib/numericInput";

type NumericInputProps = Omit<ComponentProps<typeof Input>, "type" | "value" | "onChange" | "inputMode" | "min" | "max"> &
  NumericRules & {
    value: string;
    onChange: (value: string) => void;
    min?: number;
    max?: number;
    /** caller's validation message (wins over the min/max message) */
    error?: string;
  };

/**
 * Text input that only ever holds a number. Keystrokes, pastes and drops that would break it are
 * ignored (the previous value stays). Not type="number": that lets "e"/"+" through and the
 * scroll wheel changes the value.
 */
export function NumericInput({ value, onChange, decimals, allowNegative, min, max, error, ...props }: NumericInputProps) {
  const errorId = useId();
  const message = error ?? rangeError(value, { min, max });
  return (
    <>
      <Input
        {...props}
        type="text"
        inputMode={decimals === 0 ? "numeric" : "decimal"}
        autoComplete="off"
        spellCheck={false}
        value={value}
        aria-invalid={message ? true : props["aria-invalid"]}
        aria-describedby={message ? errorId : props["aria-describedby"]}
        onChange={(e) => {
          const cleaned = cleanNumeric(e.target.value, { decimals, allowNegative });
          if (cleaned !== null) onChange(cleaned);
        }}
      />
      {message && (
        <p id={errorId} role="alert" className="text-[11px] text-neg">
          {message}
        </p>
      )}
    </>
  );
}
