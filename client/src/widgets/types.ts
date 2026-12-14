import type { JSX } from "react";
import type { Market, MarketRef } from "@/model";
import type { WidgetType } from "@/store/boards";

/** Palette sections (Insilico order). */
export type WidgetGroup = "Place trades" | "Market data" | "Your activity" | "Tools";

/** UI.md §3 contract, plus registry metadata (group, market support). */
export type WidgetModule<C> = {
  type: WidgetType;
  title: string;
  defaultConfig: C;
  defaultSize: { w: number; h: number };
  minSize: { w: number; h: number };
  Settings: (p: { config: C; onChange: (c: C) => void }) => JSX.Element;
  /** market resolved from link group or config; undefined for market-less widgets */
  View: (p: { id: string; config: C; market: MarketRef }) => JSX.Element;

  group: WidgetGroup;
  /** widget follows a market: header shows market picker + link dot drives it */
  usesMarket: boolean;
  /** allow venue "merged" in the picker (Orderbook only) */
  allowsMerged?: boolean;
  /** true = supported; string = reason shown greyed in the market picker */
  supports?: (market: Market) => true | string;
  /** widget takes only this kind: the picker leaves every other market out instead of greying it */
  marketKind?: Market["kind"];
  /** View renders its own `WidgetHeader` (frame controls + its own title) instead of the frame's title bar */
  ownsHeader?: true;
  /** shows the "Data by CoinGecko" footer (CoinGecko attribution terms) */
  dataBy?: "coingecko";
  /** not built yet: presets and the all-widgets board skip it */
  placeholder?: true;
};

// Widget config is stored untyped on the board; each module owns its shape.
// eslint-disable-next-line @typescript-eslint/no-explicit-any
export type AnyWidgetModule = WidgetModule<any>;
