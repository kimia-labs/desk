import { create } from "zustand";
import { persist } from "zustand/middleware";
import { toast } from "sonner";
import { suppressed, type AlertKind, type AlertRule } from "@/lib/alertRules";
import { persistStorage } from "@/lib/persist";

export type Alert = { key: string; kind: AlertKind; text: string; at: number };

const HISTORY_KEPT = 100;

type AlertsStore = { rules: AlertRule[]; history: Alert[] };

export const useAlerts = create<AlertsStore>()(persist((): AlertsStore => ({ rules: [], history: [] }), { name: "alerts", storage: persistStorage }));

export function addRule(rule: AlertRule) {
  useAlerts.setState((s) => ({ rules: [...s.rules, rule] }));
}

export function removeRule(id: string) {
  useAlerts.setState((s) => ({ rules: s.rules.filter((r) => r.id !== id) }));
}

/** Toast + history; false when the same key fired within 60 s. */
export function pushAlert(kind: AlertKind, key: string, text: string, at = Date.now()): boolean {
  if (suppressed(useAlerts.getState().history, key, at)) return false;
  useAlerts.setState((s) => ({ history: [{ key, kind, text, at }, ...s.history].slice(0, HISTORY_KEPT) }));
  toast.warning(text);
  return true;
}
