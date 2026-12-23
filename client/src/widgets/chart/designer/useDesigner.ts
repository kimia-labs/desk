import { useCallback, useEffect, useMemo, useRef, type RefObject } from "react";
import type { Vela } from "@luxalgo/vela";
import { formatNumber } from "@/lib/format";
import { isTyping } from "@/lib/hotkeys";
import { WIDGET_ID } from "@/lib/windows";
import type { Market } from "@/model";
import { useBoards, useWidgetLink, type LinkColor } from "@/store/boards";
import { useMarket } from "@/store/market";
import { useUi, type DesignerRequest } from "@/store/ui";
import { priceDecimals, snapToTick } from "../orderLines";
import { useChartLines } from "../useChartLines";
import { designerLines, levelOf } from "./designerLines";

// Chart order designer (ui-brief-3 §7), chart side. The linked ticket owns the order: a click asks
// it to place a preview there, a drag asks it to move a level, and the lines draw what it publishes.

const HINT_PERPS_ONLY = "Designer: perps only";
const HINT_LINK_TICKET = "Link an order ticket to this chart (same colour)";
const HINT_SAME_WINDOW = "The designer needs the chart and its ticket in the same window";
const HINT_CLICK = "Click the chart to draw an order";

type BoardsState = ReturnType<typeof useBoards.getState>;

/** First order ticket in this window sharing the chart's colour (unlinked never pairs). */
function linkedTicketId(s: BoardsState, link: LinkColor): string | null {
  if (link === "none" || WIDGET_ID) return null;
  const board = s.boards.find((b) => b.id === s.activeBoardId);
  return board?.widgets.find((w) => w.type === "order-ticket" && w.link === link)?.id ?? null;
}

export function useDesigner(chart: Vela | null, chartId: string, market: Market, container: RefObject<HTMLDivElement | null>) {
  const isOn = useUi((s) => s.designerMode);
  const link = useWidgetLink(chartId);
  const ticketId = useBoards((s) => linkedTicketId(s, link));
  const published = useUi((s) => s.designerDraft);
  const isPerp = market.kind === "perp";
  const isArmed = isOn && isPerp && ticketId !== null;
  const draft = isArmed && published?.ticketId === ticketId && published.marketId === market.id ? published : null;

  const price = useCallback((n: number) => formatNumber(n, priceDecimals(market)), [market]);
  const lines = useMemo(() => (draft ? designerLines(draft, price) : []), [draft, price]);

  const send = useCallback(
    (request: DesignerRequest) => {
      if (ticketId) useUi.getState().sendDesignerCommand(ticketId, request);
    },
    [ticketId],
  );
  const onMove = useCallback(
    (lineId: string, dropped: number) => {
      const level = levelOf(lineId);
      if (level) send({ kind: "move", level, price: snapToTick(dropped, market) });
    },
    [send, market],
  );
  useChartLines(chart, lines, onMove);

  const place = useCallback(
    (clicked: number) => {
      const last = useMarket.getState().tickers[market.id]?.last ?? 0;
      if (last > 0) send({ kind: "place", price: snapToTick(clicked, market), last });
    },
    [send, market],
  );
  usePlotClicks(chart, container, isArmed ? place : null);

  const discard = useCallback(() => send({ kind: "discard" }), [send]);
  useEscape(draft ? discard : null);

  return { draft, hint: hintFor(isOn, isPerp, ticketId, draft !== null), price, send: () => send({ kind: "submit" }), discard };
}

function hintFor(isOn: boolean, isPerp: boolean, ticketId: string | null, hasDraft: boolean) {
  if (!isOn) return null;
  if (!isPerp) return HINT_PERPS_ONLY;
  if (WIDGET_ID) return HINT_SAME_WINDOW;
  if (!ticketId) return HINT_LINK_TICKET;
  return hasDraft ? null : HINT_CLICK;
}

/**
 * Left clicks on the bare price pane: not on a drawing (or a preview line), not while a drawing
 * tool or ruler / eraser is armed. Decided at press, since a one-shot tool disarms before the click lands.
 */
function usePlotClicks(chart: Vela | null, container: RefObject<HTMLDivElement | null>, onPick: ((price: number) => void) | null) {
  const latest = useRef(onPick);
  useEffect(() => {
    latest.current = onPick;
  }, [onPick]);
  const isEnabled = onPick !== null;

  useEffect(() => {
    const el = container.current;
    if (!chart || !el || !isEnabled) return;
    let hovered: string | null = null;
    let isPressFree = false;
    const onPress = (e: PointerEvent) => {
      isPressFree = e.button === 0 && hovered === null && chart.drawings.getTool() === null && !chart.drawings.getMode();
    };
    el.addEventListener("pointerdown", onPress, { capture: true });
    const offHover = chart.on("drawing:hover", ({ id }) => {
      hovered = id;
    });
    const offClick = chart.renderer.onClick((e) => {
      if (!isPressFree || e.price === null || e.paneKind === "study") return;
      latest.current?.(e.price);
    });
    return () => {
      el.removeEventListener("pointerdown", onPress, { capture: true });
      offHover();
      offClick();
    };
  }, [chart, container, isEnabled]);
}

function useEscape(onEscape: (() => void) | null) {
  useEffect(() => {
    if (!onEscape) return;
    const onKey = (e: KeyboardEvent) => {
      // Esc in a dialog or menu closes that, not the preview
      const inOverlay = (e.target as HTMLElement).closest?.("[role=dialog],[role=menu],[role=listbox]");
      if (e.key === "Escape" && !isTyping(e.target) && !inOverlay) onEscape();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onEscape]);
}
