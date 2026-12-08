import { useEffect, useEffectEvent, useRef, useState } from "react";
import { useUi, type DesignerCommand, type DesignerDraft } from "@/store/ui";
import { designerShape, moveDesigned, placeDesigned, type DesignerInputs, type DesignerSource, type PriceContext } from "./designerDraft";

type Params = {
  id: string;
  marketId: string;
  /** perps only */
  isEnabled: boolean;
  inputs: DesignerInputs;
  source: DesignerSource;
  ctx: PriceContext;
  label: string;
  reason: string | null;
  rungs: number[];
  apply: (next: DesignerInputs) => void;
  submit: () => void;
};

/**
 * The ticket's side of the chart order designer (ui-brief-3 §7). The ticket's own inputs stay the
 * single source of truth: chart commands rewrite them, and the preview the chart draws is derived
 * from them and published read-only. Designer mode off or another market ends the preview.
 */
export function useDesignerDraft(p: Params) {
  const isDesignerOn = useUi((s) => s.designerMode);
  const command = useUi((s) => s.designerCommand);
  const seen = useRef(command?.nonce);
  /** market the preview was placed on; null = no preview */
  const [placedOn, setPlacedOn] = useState<string | null>(null);
  const isLive = isDesignerOn && p.isEnabled && placedOn === p.marketId;
  if (placedOn !== null && !isLive) setPlacedOn(null);

  const handle = useEffectEvent((c: DesignerCommand) => {
    if (c.ticketId !== p.id || !isDesignerOn || !p.isEnabled) return;
    if (c.kind === "place") {
      setPlacedOn(p.marketId);
      return p.apply(placeDesigned(p.inputs, c.price, { ...p.ctx, last: c.last }));
    }
    if (!isLive) return;
    if (c.kind === "move") return p.apply(moveDesigned(p.inputs, c.level, c.price, p.ctx));
    if (c.kind === "submit") return p.submit();
    setPlacedOn(null);
  });

  useEffect(() => {
    if (!command || command.nonce === seen.current) return;
    seen.current = command.nonce;
    handle(command);
  }, [command]);

  const draft: DesignerDraft | null = isLive
    ? { ticketId: p.id, marketId: p.marketId, isLong: p.inputs.isLong, label: p.label, reason: p.reason, rungs: p.rungs, ...designerShape(p.source) }
    : null;
  usePublish(p.id, draft);

  return { end: () => setPlacedOn(null) };
}

/** Writes the preview to the store when it changes; clears it (if still ours) when it ends or the ticket unmounts. */
function usePublish(ticketId: string, draft: DesignerDraft | null) {
  const key = JSON.stringify(draft);
  useEffect(() => {
    const ui = useUi.getState();
    if (key !== "null") ui.set({ designerDraft: JSON.parse(key) as DesignerDraft });
    else if (ui.designerDraft?.ticketId === ticketId) ui.set({ designerDraft: null });
  }, [key, ticketId]);
  useEffect(
    () => () => {
      if (useUi.getState().designerDraft?.ticketId === ticketId) useUi.getState().set({ designerDraft: null });
    },
    [ticketId],
  );
}
