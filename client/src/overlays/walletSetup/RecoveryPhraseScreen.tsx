import { useId, useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { pickConfirmPositions, wordIsWrong, wordMatches } from "@/overlays/walletSetup/recoveryPhrase";

export const UNCONFIRMED_PHRASE_WARNING =
  "Your wallet already exists. If you leave before confirming the phrase, you can view it later via Export.";

/** Shown once, right after create. The wallet already exists: there is no way back from here. */
export function RecoveryPhrase({ words, onConfirmed }: { words: string[]; onConfirmed: () => void }) {
  const [isConfirming, setIsConfirming] = useState(false);
  return (
    <div className="flex flex-col gap-3">
      {isConfirming ? (
        <ConfirmWords words={words} onConfirmed={onConfirmed} onShowAgain={() => setIsConfirming(false)} />
      ) : (
        <PhraseGrid words={words} onContinue={() => setIsConfirming(true)} />
      )}
      <p className="text-[11px] text-muted-foreground">{UNCONFIRMED_PHRASE_WARNING}</p>
    </div>
  );
}

function PhraseGrid({ words, onContinue }: { words: string[]; onContinue: () => void }) {
  return (
    <>
      <p className="text-[12px] font-medium text-warn">
        Write these down. Anyone with them controls your funds. Desk can't recover them.
      </p>
      <ol className="grid grid-cols-3 gap-2" aria-label="Recovery phrase">
        {words.map((word, i) => (
          <li key={i} className="flex gap-2 rounded-md border border-border px-2 py-1.5 font-mono text-[12px] select-text">
            <span className="w-5 text-right text-muted-foreground">{i + 1}</span>
            <span>{word}</span>
          </li>
        ))}
      </ol>
      <Button onClick={onContinue}>I wrote it down</Button>
    </>
  );
}

type ConfirmProps = { words: string[]; onConfirmed: () => void; onShowAgain: () => void };

function ConfirmWords({ words, onConfirmed, onShowAgain }: ConfirmProps) {
  const id = useId();
  const [positions] = useState(() => pickConfirmPositions(words.length));
  const [typed, setTyped] = useState(() => positions.map(() => ""));
  const isComplete = positions.every((pos, i) => wordMatches(typed[i], words[pos]));
  const setWord = (index: number, value: string) => setTyped(typed.map((t, i) => (i === index ? value : t)));

  return (
    <form
      className="flex flex-col gap-3"
      onSubmit={(e) => {
        e.preventDefault();
        if (isComplete) onConfirmed();
      }}
    >
      <p className="text-[12px] text-muted-foreground">Type these words from your recovery phrase.</p>
      {positions.map((pos, i) => {
        const isWrong = wordIsWrong(typed[i], words[pos]);
        return (
          <div key={pos} className="flex flex-col gap-1">
            <label htmlFor={`${id}-${pos}`} className="text-[12px] text-muted-foreground">
              Word #{pos + 1}
            </label>
            <Input
              id={`${id}-${pos}`}
              value={typed[i]}
              onChange={(e) => setWord(i, e.target.value)}
              autoFocus={i === 0}
              autoComplete="off"
              autoCorrect="off"
              autoCapitalize="off"
              spellCheck={false}
              data-1p-ignore
              className="font-mono text-[12px]"
              aria-invalid={isWrong || undefined}
            />
            {isWrong && <p className="text-[11px] text-neg">That isn't word #{pos + 1}.</p>}
          </div>
        );
      })}
      <div className="flex gap-2">
        <Button type="button" variant="ghost" onClick={onShowAgain}>
          Show phrase again
        </Button>
        <Button type="submit" className="flex-1" disabled={!isComplete}>
          Continue
        </Button>
      </div>
    </form>
  );
}
