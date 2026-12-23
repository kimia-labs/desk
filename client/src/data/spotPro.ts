import type { CopyConfig, CopyState, OwnRpc, TelegramStatus, SpotOrder, SpotOrderRequest } from "@/gen";

/** Protected swaps, resting spot orders and the trader's own RPC. All of it runs in Rust on this Mac. */
export interface SpotProSource {
  /** Jito tip in lamports every swap pays; null = protected sending is off. */
  spotProtection(): Promise<number | null>;
  spotProtectionSet(tipLamports: number | null): Promise<void>;
  /** This wallet's spot orders, newest first, with the last finished ones. */
  spotOrders(): Promise<SpotOrder[]>;
  /** Desk watches the price and swaps by itself, only while it is open and unlocked. */
  spotOrderPlace(order: SpotOrderRequest): Promise<SpotOrder>;
  /** Rejects once the swap is sent. */
  spotOrderCancel(id: string): Promise<void>;
  /** Followed wallets and what Desk did with their trades. Limits are kept and checked in Rust. */
  copyList(): Promise<CopyState>;
  /** A new follow, switched off. */
  copyAdd(config: CopyConfig): Promise<CopyState>;
  copyUpdate(id: string, config: CopyConfig): Promise<CopyState>;
  /** On: Desk trades by itself. Rejects while Desk is locked or asks on every trade. */
  copySetOn(id: string, on: boolean): Promise<CopyState>;
  copyRemove(id: string): Promise<CopyState>;
  /** Panic: switches copy trading off and cancels waiting spot orders but stop-losses. Resolves to what is already sent. */
  autoStopAll(): Promise<string[]>;
  /** Lets the connected Telegram chat send /positions, /close, /cancel and /panic. */
  telegramCommandsSet(on: boolean): Promise<TelegramStatus>;
  /** The trader's own Solana RPC, masked: the address may hold a key. */
  rpcGet(): Promise<OwnRpc>;
  /** Tests it first (must answer for Solana mainnet), then every read and send uses it. */
  rpcSet(url: string): Promise<OwnRpc>;
  rpcReset(): Promise<OwnRpc>;
}
