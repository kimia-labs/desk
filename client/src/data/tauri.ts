import { Channel, invoke } from "@tauri-apps/api/core";
import type { StreamEvent } from "@/model";
import { toErrorDto, type DataSource } from "./source";

// Rust backend (client/src-tauri). Commands are snake_case, args camelCase; failures
// reject with ErrorDto, normalised here so callers can always read `kind`.

const call = async <T>(cmd: string, args?: Record<string, unknown>): Promise<T> => {
  try {
    return await invoke<T>(cmd, args);
  } catch (e) {
    throw toErrorDto(e);
  }
};

export const tauriSource: DataSource = {
  kind: "rust",

  markets: (venue) => call("markets", { venue }),
  tickers: (venue) => call("tickers", { venue }),
  events: () => call("events"),
  book: (venue, symbol) => call("book", { venue, symbol }),
  candles: (venue, symbol, interval, from, to) => call("candles", { venue, symbol, interval, from, to }),
  news: () => call("news"),
  calendar: (from, to) => call("calendar", { from, to }),

  account: (venue) => call("account", { venue }),
  desk: () => call("desk"),
  fills: (venue) => call("fills", { venue }),

  placeOrder: (venue, req) => call("place_order", { venue, req }),
  cancelOrder: (venue, symbol, venueOrderId) => call("cancel_order", { venue, symbol, venueOrderId }),
  setPositionTpsl: (venue, symbol, side, takeProfit, stopLoss) =>
    call("set_position_tpsl", { venue, symbol, side, takeProfit: takeProfit ?? null, stopLoss: stopLoss ?? null }),
  cancelAll: (venue, symbol) => call("cancel_all", { venue, symbol: symbol ?? null }),
  orderStatus: (venue, clientId) => call("order_status", { venue, clientId }),

  walletStatus: () => call("wallet_status"),
  walletCreate: () => call("wallet_create"),
  walletImport: (secret) => call("wallet_import", { secret }),
  walletWatch: (pubkey) => call("wallet_watch", { pubkey }),
  walletExport: () => call("wallet_export"),
  walletDelete: () => call("wallet_delete"),

  securityGet: () => call("security_get"),
  securitySet: (mode) => call("security_set", { mode }),

  phoenixRegister: () => call("phoenix_register"),
  phoenixFunds: (direction, asset, amount) => call(`phoenix_${direction}`, { asset, amount }),
  pacificaBindAgent: () => call("pacifica_bind_agent"),
  pacificaClaimAccess: (code) => call("pacifica_claim_access", { code }),
  pacificaWithdraw: (amount) => call("pacifica_withdraw", { amount }),
  jupiterClaim: (positionPubkey) => call("jupiter_claim", { positionPubkey }),

  openStream(onEvent) {
    const channel = new Channel<StreamEvent>();
    let open = true;
    channel.onmessage = (e) => open && onEvent(e);
    void call("stream_open", { channel }).catch((e) => console.error("stream_open failed", e));
    // Rust drops the old channel when a new one opens; closing just stops listening
    return () => {
      open = false;
    };
  },
  setSubs(subs) {
    void call("stream_set", { subs }).catch((e) => console.error("stream_set failed", e));
  },
};
