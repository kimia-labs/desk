import { useState } from "react";
import { IconRefresh } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { toErrorDto } from "@/data/source";
import { SettingRow } from "@/overlays/settings/SettingRow";
import { checkForUpdate, installUpdate, useUpdates } from "@/store/updates";

export function UpdateRow() {
  const { status, isBusy } = useUpdates();
  const [isChecking, setChecking] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const check = async () => {
    setChecking(true);
    setError(null);
    await checkForUpdate().catch((e) => setError(toErrorDto(e).message));
    setChecking(false);
  };

  if (status && !status.configured) {
    return <SettingRow icon={IconRefresh} title="Updates" description={`Desk ${status.current}. Automatic updates are not set up in this build.`} />;
  }
  const next = status?.available;
  if (next) {
    return (
      <SettingRow icon={IconRefresh} title={`Desk ${next.version} is available`} description={`You have ${status.current}. Desk restarts and locks. Not while algos run.`} isStacked>
        <div className="flex flex-col items-start gap-2">
          {next.notes && <p className="max-h-40 w-full overflow-y-auto whitespace-pre-wrap text-[12px] text-muted-foreground select-text">{next.notes}</p>}
          <Button size="sm" disabled={isBusy} onClick={() => void installUpdate(next.version)}>
            {isBusy ? "Installing…" : "Install and restart"}
          </Button>
        </div>
      </SettingRow>
    );
  }
  const current = status ? `Desk ${status.current} is the latest version` : "See if there is a newer version of Desk";
  return (
    <SettingRow icon={IconRefresh} title="Updates" description={<span role="status">{error ?? current}</span>}>
      <Button variant="secondary" size="sm" disabled={isChecking} onClick={() => void check()}>
        {isChecking ? "Checking…" : "Check"}
      </Button>
    </SettingRow>
  );
}
