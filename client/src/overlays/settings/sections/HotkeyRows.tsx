import { useState, type KeyboardEvent } from "react";
import { toast } from "sonner";
import { IconKeyboard, IconRefresh } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { DEFAULT_HOTKEYS, HOTKEY_ACTIONS, HOTKEY_LABEL, bindingProblem, formatCombo, keyCombo, type HotkeyAction } from "@/lib/hotkeys";
import { cn } from "@/lib/utils";
import { useSettings } from "@/store/settings";
import { SettingRow } from "@/overlays/settings/SettingRow";

/** Esc while recording a hotkey cancels the recording, not the modal. */
export const keepOpenWhileRecording = (e: globalThis.KeyboardEvent) => {
  if (e.target instanceof Element && e.target.closest("[data-recording]")) e.preventDefault();
};

/** Rebind: click a combo, press the new one (Esc cancels). Trading hotkeys are off while Settings is open. */
export function HotkeyRows() {
  const hotkeys = useSettings((s) => s.hotkeys);
  const [recording, setRecording] = useState<HotkeyAction | null>(null);
  const record = (action: HotkeyAction) => (e: KeyboardEvent<HTMLButtonElement>) => {
    e.preventDefault();
    e.stopPropagation();
    if (e.key === "Escape") return setRecording(null);
    const combo = keyCombo(e.nativeEvent);
    if (!combo) return;
    const problem = bindingProblem(hotkeys, action, combo);
    if (problem) return void toast.error(problem);
    useSettings.getState().set({ hotkeys: { ...hotkeys, [action]: combo } });
    setRecording(null);
  };
  return (
    <>
      <SettingRow icon={IconRefresh} title="Reset hotkeys" description="Hotkeys act on the focused widget's market">
        <Button variant="secondary" size="sm" onClick={() => useSettings.getState().set({ hotkeys: DEFAULT_HOTKEYS })}>
          Reset to defaults
        </Button>
      </SettingRow>
      {HOTKEY_ACTIONS.map((action) => {
        const isRecording = recording === action;
        return (
          <SettingRow key={action} icon={IconKeyboard} title={HOTKEY_LABEL[action]} description="Hotkey">
            <Button
              variant="secondary"
              size="sm"
              data-recording={isRecording || undefined}
              aria-label={isRecording ? `Press the new keys for ${HOTKEY_LABEL[action]}, Escape cancels` : `Change ${HOTKEY_LABEL[action]} hotkey`}
              onClick={() => setRecording(action)}
              onBlur={() => isRecording && setRecording(null)}
              onKeyDown={isRecording ? record(action) : undefined}
              className={cn("min-w-24 tabular-nums", isRecording && "text-warn")}
            >
              {isRecording ? "Press keys…" : hotkeys[action] ? <kbd>{formatCombo(hotkeys[action])}</kbd> : "Set keys"}
            </Button>
          </SettingRow>
        );
      })}
    </>
  );
}
