import { create } from "zustand";
import { source } from "@/data/source";

/** What the sensitive confirm dialog is asking for; null = closed. */
export type SensitiveRequest = {
  id: number;
  reason: string;
  /** no Touch ID option: the command needs the password itself */
  passwordOnly: boolean;
  /** omit password = Touch ID */
  run: (password?: string) => Promise<void>;
  finish: (ok: boolean) => void;
};

export const useSensitive = create<{ request: SensitiveRequest | null }>()(() => ({ request: null }));
let lastId = 0;

/**
 * Opens the confirm dialog and runs `run` with the password (or Touch ID).
 * Resolves `{ value }` once it succeeded, null if the user cancelled.
 */
export function confirmWith<T>(reason: string, run: (password?: string) => Promise<T>): Promise<{ value: T } | null> {
  return openRequest(reason, false, run);
}

/** Like confirmWith, password only (e.g. turning Touch ID on or off). */
export function confirmWithPassword<T>(reason: string, run: (password: string) => Promise<T>): Promise<{ value: T } | null> {
  return openRequest(reason, true, (password) => run(password ?? ""));
}

function openRequest<T>(reason: string, passwordOnly: boolean, run: (password?: string) => Promise<T>): Promise<{ value: T } | null> {
  // one dialog at a time: a newer request cancels the open one
  useSensitive.getState().request?.finish(false);
  const id = ++lastId;
  return new Promise((resolve) => {
    let result: { value: T } | null = null;
    useSensitive.setState({
      request: {
        id,
        reason,
        passwordOnly,
        run: async (password) => void (result = { value: await run(password) }),
        finish: (ok) => {
          if (useSensitive.getState().request?.id === id) useSensitive.setState({ request: null });
          resolve(ok ? result : null);
        },
      },
    });
  });
}

/** Single-use signer approval (60 s) for the next deposit / withdraw / venue setup. */
export async function confirmSensitive(reason: string): Promise<boolean> {
  return (await confirmWith(reason, (password) => source.confirmSensitive(password))) !== null;
}
