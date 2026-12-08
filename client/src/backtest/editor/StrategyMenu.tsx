import { useState } from "react";
import { IconChevronDown, IconCopy, IconFileCode, IconPencil, IconPlus, IconTrash } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { createStrategy, deleteStrategy, isStrategyName, openStrategy, renameStrategy, useBacktest } from "../useBacktest";

type Ask = { mode: "new" } | { mode: "copy"; from: string } | { mode: "rename"; from: string };

/** Strategy picker: switch, new (blank or copy of the open one), rename, delete. */
export function StrategyMenu() {
  const name = useBacktest((s) => s.name);
  const strategies = useBacktest((s) => s.strategies) ?? [];
  const [ask, setAsk] = useState<Ask | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);

  return (
    <>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button variant="ghost" className="min-w-0 max-w-64 justify-start gap-1.5 px-2 text-[13px] font-medium" aria-label={`Strategy: ${name ?? "none"}`}>
            <IconFileCode className="text-muted-foreground" aria-hidden />
            <span className="truncate">{name ? `${name}.py` : "No strategy"}</span>
            <IconChevronDown className="text-muted-foreground" aria-hidden />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="start" className="max-h-96 w-64">
          {strategies.length > 0 && (
            <>
              <DropdownMenuRadioGroup value={name ?? ""} onValueChange={(v) => void openStrategy(v)}>
                {strategies.map((s) => (
                  <DropdownMenuRadioItem key={s} value={s} className="truncate">
                    {s}
                  </DropdownMenuRadioItem>
                ))}
              </DropdownMenuRadioGroup>
              <DropdownMenuSeparator />
            </>
          )}
          <DropdownMenuItem onSelect={() => setAsk({ mode: "new" })}>
            <IconPlus aria-hidden /> New strategy…
          </DropdownMenuItem>
          {name && (
            <>
              <DropdownMenuItem onSelect={() => setAsk({ mode: "copy", from: name })}>
                <IconCopy aria-hidden /> Duplicate…
              </DropdownMenuItem>
              <DropdownMenuItem onSelect={() => setAsk({ mode: "rename", from: name })}>
                <IconPencil aria-hidden /> Rename…
              </DropdownMenuItem>
              <DropdownMenuItem variant="destructive" onSelect={() => setConfirmDelete(true)}>
                <IconTrash aria-hidden /> Delete…
              </DropdownMenuItem>
            </>
          )}
        </DropdownMenuContent>
      </DropdownMenu>

      <NameDialog ask={ask} taken={strategies} onClose={() => setAsk(null)} />
      <ConfirmDialog
        open={confirmDelete}
        onOpenChange={setConfirmDelete}
        title={`Delete ${name}.py?`}
        description="The file is removed from the strategies folder. Past runs keep their own copy."
        confirmLabel="Delete"
        onConfirm={() => void deleteStrategy()}
      />
    </>
  );
}

const TITLES = { new: "New strategy", copy: "Duplicate strategy", rename: "Rename strategy" };

function NameDialog({ ask, taken, onClose }: { ask: Ask | null; taken: string[]; onClose: () => void }) {
  const [value, setValue] = useState("");
  const [touched, setTouched] = useState(false);
  const open = ask !== null;
  const error = !isStrategyName(value)
    ? "Letters, digits, - and _ only (max 64)"
    : taken.includes(value)
      ? `${value} already exists`
      : undefined;

  const submit = () => {
    setTouched(true);
    if (!ask || error) return;
    if (ask.mode === "rename") void renameStrategy(value);
    else void createStrategy(value, ask.mode === "copy" ? ask.from : undefined);
    onClose();
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(o) => {
        if (o) return;
        onClose();
        setTouched(false);
      }}
    >
      <DialogContent
        className="sm:max-w-sm"
        onOpenAutoFocus={() => {
          setValue(ask && ask.mode !== "new" ? `${ask.from}${ask.mode === "copy" ? "_copy" : ""}` : "");
          setTouched(false);
        }}
      >
        <form
          onSubmit={(e) => {
            e.preventDefault();
            submit();
          }}
          className="flex flex-col gap-4"
        >
          <DialogHeader>
            <DialogTitle>{ask ? TITLES[ask.mode] : ""}</DialogTitle>
            <DialogDescription>Saved as a .py file in the strategies folder.</DialogDescription>
          </DialogHeader>
          <div className="flex flex-col gap-1.5">
            <Input
              autoFocus
              aria-label="Strategy name"
              placeholder="my_strategy"
              value={value}
              spellCheck={false}
              aria-invalid={touched && !!error}
              aria-describedby="strategy-name-error"
              onChange={(e) => setValue(e.target.value.trim())}
            />
            <p id="strategy-name-error" role={touched && error ? "alert" : undefined} className="min-h-4 text-[11px] text-neg">
              {touched ? error : ""}
            </p>
          </div>
          <DialogFooter>
            <Button type="button" variant="ghost" onClick={onClose}>
              Cancel
            </Button>
            <Button type="submit">{ask?.mode === "rename" ? "Rename" : "Create"}</Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
