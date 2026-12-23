import type { SecurityMode } from "@/model";
import type { TicketIntent } from "@/store/ui";

// Desk's other windows: a widget popped out for a second monitor runs the same page at `?widget=<id>`.
// In the app Rust opens them (src-tauri/src/popouts.rs); the browser preview uses pop-ups.

const isTauri = "__TAURI_INTERNALS__" in window;

/** The widget this window shows; null in the main window. */
export const WIDGET_ID = new URLSearchParams(globalThis.location?.search ?? "").get("widget");

/** Where a widget window was, in points. */
export type Frame = { x: number; y: number; w: number; h: number };

export type Message =
  | { kind: "intent"; intent: TicketIntent }
  /** the wallet in use changed */
  | { kind: "wallet" }
  /** locked, unlocked, or another security mode */
  | { kind: "session"; mode: SecurityMode }
  | { kind: "portfolio" }
  /** browser preview only: the app hears it from Rust */
  | { kind: "closed"; id: string };

const channel = isTauri || !("BroadcastChannel" in globalThis) ? null : new BroadcastChannel("desk-windows");

const invoke = async <T>(cmd: string, args: Record<string, unknown>) => (await import("@tauri-apps/api/core")).invoke<T>(cmd, args);

/** To every other window. */
export function say(message: Message) {
  if (isTauri) void invoke("windows_say", { text: JSON.stringify(message) }).catch((e) => console.error("windows_say failed", e));
  else channel?.postMessage(message);
}

function follow(start: () => Promise<() => void>): () => void {
  const off = start();
  off.catch((e) => console.error("window events failed", e));
  return () => void off.then((stop) => stop(), () => {});
}

export function onSaid(cb: (message: Message) => void): () => void {
  if (!isTauri) {
    const listener = (e: MessageEvent<Message>) => cb(e.data);
    channel?.addEventListener("message", listener);
    return () => channel?.removeEventListener("message", listener);
  }
  return follow(async () => {
    const [{ listen }, { getCurrentWindow }] = await Promise.all([import("@tauri-apps/api/event"), import("@tauri-apps/api/window")]);
    const own = getCurrentWindow().label;
    return listen<{ from: string; text: string }>("window-said", ({ payload }) => payload.from !== own && cb(JSON.parse(payload.text) as Message));
  });
}

/** Rejects when no window could be opened. */
export async function openWidgetWindow(id: string, title: string, frame?: Frame): Promise<void> {
  if (isTauri) return invoke("widget_window_open", { id, title, frame: frame ?? null });
  if (!window.open(`${location.pathname}?widget=${id}`, `widget-${id}`, "popup,width=720,height=480")) throw new Error("the browser blocked the pop-up");
}

/** Closes a widget's window, as its red button does. */
export async function closeWidgetWindow(id: string): Promise<void> {
  if (isTauri) return invoke("widget_window_close", { id });
  window.close();
}

/** The user closed a widget's window. Quitting Desk doesn't count. */
export function onWidgetClosed(cb: (id: string) => void): () => void {
  if (!isTauri) return onSaid((m) => m.kind === "closed" && cb(m.id));
  return follow(async () => (await import("@tauri-apps/api/event")).listen<string>("widget-closed", (e) => cb(e.payload)));
}

const FRAME_SETTLE_MS = 400;

/** Tells where this window is each time it was moved or resized. */
export function onFrame(cb: (frame: Frame) => void): () => void {
  if (!isTauri) return () => {};
  return follow(async () => {
    const win = (await import("@tauri-apps/api/window")).getCurrentWindow();
    const frame: Frame = { x: window.screenX, y: window.screenY, w: window.innerWidth, h: window.innerHeight };
    let timer: ReturnType<typeof setTimeout> | undefined;
    const settle = () => {
      clearTimeout(timer);
      timer = setTimeout(() => cb({ ...frame }), FRAME_SETTLE_MS);
    };
    // events are in pixels of the screen the window is on
    const points = (px: number) => Math.round(px / window.devicePixelRatio);
    const offs = await Promise.all([
      win.onMoved(({ payload }) => (Object.assign(frame, { x: points(payload.x), y: points(payload.y) }), settle())),
      win.onResized(({ payload }) => (Object.assign(frame, { w: points(payload.width), h: points(payload.height) }), settle())),
    ]);
    return () => {
      clearTimeout(timer);
      offs.forEach((off) => off());
    };
  });
}
