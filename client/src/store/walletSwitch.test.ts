import { beforeAll, expect, test } from "bun:test";

// setWallet and the mock's several wallets, together: what a switch leaves behind

let account: typeof import("./account");
let ui: typeof import("./ui");
let sensitive: typeof import("@/lib/sensitive");
let source: import("@/data/source").DataSource;

beforeAll(async () => {
  globalThis.window ??= globalThis as never;
  globalThis.localStorage ??= { getItem: () => null, setItem: () => {}, removeItem: () => {} } as never;
  source = await (await import("@/data/source")).initSource("mock");
  account = await import("./account");
  ui = await import("./ui");
  sensitive = await import("@/lib/sensitive");
  // other test files share this mock: start as a Mac with one new wallet
  for (const a of await source.algoList()) await source.algoPause(a.id).catch(() => {});
  while ((await source.walletStatus()).wallets.length > 0) await source.walletDelete(PW);
});

const PW = "test password 123"; // the one the other mock tests set
const code = (p: Promise<unknown>) => p.then(() => "ok", (e: { code?: string }) => e.code);

test("switching clears what belonged to the last wallet", async () => {
  account.setWallet((await source.walletCreate(PW, true)).status);
  const first = account.useAccount.getState().wallet;
  expect(first.wallets.map((w) => [w.id, w.active, w.needsBackup])).toEqual([["main", true, true]]);
  account.useAccount.setState({ desk: await source.desk() });
  expect((await source.desk()).totalEquityUsd).toBeGreaterThan(0);
  ui.useUi.setState({ venueGates: { phoenix: "not_onboarded" }, funds: { venue: "phoenix", direction: "deposit" } });
  const asked = sensitive.confirmWith("Deposit", async () => "signed");
  const epoch = account.useAccount.getState().walletEpoch;

  account.setWallet((await source.walletCreate(PW, true, "Second")).status);
  const s = account.useAccount.getState();
  expect(s.wallet.pubkey).not.toBe(first.pubkey);
  expect(s.desk).toBeNull();
  expect(s.walletBalances).toBeNull();
  expect(s.walletEpoch).toBe(epoch + 1);
  expect(await asked).toBeNull();
  expect(ui.useUi.getState()).toMatchObject({ venueGates: {}, funds: null });
  await Bun.sleep(10);
  expect(account.useAccount.getState().desk?.totalEquityUsd).toBe(0);

  account.setWallet({ ...s.wallet, touchId: false });
  expect(account.useAccount.getState().walletEpoch).toBe(epoch + 1);
});

test("the mock refuses to leave running algos, pauses them when asked, and keeps them apart", async () => {
  const spec = { venue: "phoenix", symbol: "SOL", side: "buy", size: "1", reduceOnly: false, kind: { type: "twap", schedule: { durationSecs: 600, slices: 4, jitterPct: 0, irregular: false }, slice: "market" } };
  await source.walletSwitch("main", false); // the sample wallet has the margin
  expect(await source.algoStart(spec as never)).toMatchObject({ status: "running" });
  expect(await code(source.walletSwitch("w2", false))).toBe("algos_running");
  await source.walletSwitch("w2", true);
  expect(await source.algoList()).toEqual([]);
  await source.walletSwitch("main", false);
  expect((await source.algoList()).at(-1)?.status).toBe("paused");
  const back = await source.walletSwitch("w2", false);
  expect(back.wallets.find((w) => w.active)?.name).toBe("Second");
  expect(await code(source.walletWatch(back.pubkey!, "twin"))).toBe("wallet_exists");
  const left = await source.walletDelete(PW);
  expect(left.wallets.map((w) => w.id)).toEqual(["main"]);
  await source.walletDelete(PW);
  expect((await source.walletStatus()).passwordSet).toBe(false);
  account.useAccount.setState({ wallet: await source.walletStatus(), desk: null });
  await source.walletCreate(PW, true); // for the other files
});

test("a copied key counts as a backup only once the user saved it, and never reaches the page", async () => {
  const actions = await import("@/overlays/settings/walletActions");
  account.setWallet(await source.walletStatus());
  const needsBackup = () => account.useAccount.getState().wallet.wallets.find((w) => w.active)?.needsBackup;
  const copied = actions.copySecret();
  const request = sensitive.useSensitive.getState().request!;
  await request.run(PW);
  request.finish(true);
  expect(await copied).toBe(true);
  expect(await source.walletExport(PW)).toBeUndefined();
  expect(needsBackup()).toBe(true);
  await actions.confirmSaved();
  expect(needsBackup()).toBe(false);
});
