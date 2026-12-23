import { useState, type ComponentProps } from "react";
import { IconEye, IconEyeOff } from "@tabler/icons-react";
import { InputGroup, InputGroupAddon, InputGroupButton, InputGroupInput } from "@/components/ui/input-group";

/** Password field with an eye button to show what was typed. Hidden again whenever the form is reopened. */
export function PasswordInput({ disabled, ...props }: Omit<ComponentProps<"input">, "type">) {
  const [isShown, setIsShown] = useState(false);
  return (
    <InputGroup>
      <InputGroupInput {...props} type={isShown ? "text" : "password"} disabled={disabled} autoCorrect="off" autoCapitalize="off" spellCheck={false} />
      <InputGroupAddon align="inline-end">
        <InputGroupButton size="icon-xs" aria-label="Show password" aria-pressed={isShown} title={isShown ? "Hide password" : "Show password"} disabled={disabled} onClick={() => setIsShown(!isShown)}>
          {isShown ? <IconEyeOff aria-hidden /> : <IconEye aria-hidden />}
        </InputGroupButton>
      </InputGroupAddon>
    </InputGroup>
  );
}
