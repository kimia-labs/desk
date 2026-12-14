import { useEffect, useState, type DependencyList } from "react";
import type { ErrorDto } from "@/model";
import { toErrorDto } from "@/data/source";

type Visibility = Pick<Document, "hidden" | "addEventListener" | "removeEventListener">;

/** Runs `tick` now and `everyMs` after each finish; paused while the app is hidden, runs again when shown. Returns stop. */
export function startPoll(tick: () => Promise<unknown>, everyMs: number, doc: Visibility = document): () => void {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let running = false;
  let stopped = false;
  const run = async () => {
    timer = undefined;
    if (stopped || doc.hidden) return;
    running = true;
    await tick().catch(() => {});
    running = false;
    if (!stopped && !doc.hidden) timer = setTimeout(run, everyMs);
  };
  const onVisibility = () => {
    if (doc.hidden) {
      clearTimeout(timer);
      timer = undefined;
    } else if (!timer && !running) void run();
  };
  doc.addEventListener("visibilitychange", onVisibility);
  void run();
  return () => {
    stopped = true;
    clearTimeout(timer);
    doc.removeEventListener("visibilitychange", onVisibility);
  };
}

export type Poll<T> = { data?: T; error?: ErrorDto; loading: boolean };

/**
 * Every CoinGecko poll goes through here (credit budget). Restarts, with cleared data, when `deps`
 * change; a failed call keeps the last data next to the error.
 */
export function usePoll<T>(fetch: () => Promise<T>, everyMs: number, deps: DependencyList): Poll<T> {
  const [state, setState] = useState<{ data?: T; error?: ErrorDto }>({});
  useEffect(() => {
    let alive = true;
    setState({});
    const stop = startPoll(
      () =>
        fetch().then(
          (data) => alive && setState({ data }),
          (e: unknown) => alive && setState((s) => ({ data: s.data, error: toErrorDto(e) })),
        ),
      everyMs,
    );
    return () => {
      alive = false;
      stop();
    };
  }, [everyMs, ...deps]);
  return { ...state, loading: state.data === undefined && state.error === undefined };
}
