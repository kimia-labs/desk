import type { SpotProSource } from "./spotPro";

type Call = <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;

export const spotProTauri = (call: Call): SpotProSource => ({
  spotProtection: () => call("spot_protection"),
  spotProtectionSet: (tipLamports) => call("spot_protection_set", { tipLamports }),
  spotOrders: () => call("spot_orders"),
  spotOrderPlace: (order) => call("spot_order_place", { order }),
  spotOrderCancel: (id) => call("spot_order_cancel", { id }),
  copyList: () => call("copy_list"),
  copyAdd: (config) => call("copy_add", { config }),
  copyUpdate: (id, config) => call("copy_update", { id, config }),
  copySetOn: (id, on) => call("copy_set_on", { id, on }),
  copyRemove: (id) => call("copy_remove", { id }),
  autoStopAll: () => call("auto_stop_all"),
  telegramCommandsSet: (on) => call("telegram_commands_set", { on }),
  rpcGet: () => call("rpc_get"),
  rpcSet: (url) => call("rpc_set", { url }),
  rpcReset: () => call("rpc_reset"),
});
