import { expect, test } from "bun:test";

const YOU = "AJooF3xRkSx1PUC5Y9dNZHy9LMHcx5xKhPxj4iW4jepf";

const PW = "test password 123"; // the one the other mock tests set

test("a send needs its own approval, goes out once and is listed", async () => {
  globalThis.window ??= globalThis as never;
  globalThis.localStorage ??= { getItem: () => null, setItem: () => {}, removeItem: () => {} } as never;
  const mockSource = await (await import("./source")).initSource("mock");
  await mockSource.walletCreate(PW, true).catch(() => {});
  await expect(mockSource.sendPrepare("nope", null, "0.1")).rejects.toMatchObject({ kind: "rejected" });
  await expect(mockSource.sendPrepare(YOU, null, "100")).rejects.toMatchObject({ kind: "rejected" });
  const other = await mockSource.sendPrepare(YOU, null, "0.2");
  const p = await mockSource.sendPrepare(YOU, null, "0.1");
  await mockSource.sendApprove(other.id, PW);
  await expect(mockSource.sendFunds(p.id)).rejects.toMatchObject({ kind: "signer" });
  const again = await mockSource.sendPrepare(YOU, null, "0.1");
  await mockSource.sendApprove(again.id, PW);
  const before = (await mockSource.walletBalances()).sol;
  const tx = await mockSource.sendFunds(again.id);
  await expect(mockSource.sendFunds(again.id)).rejects.toMatchObject({ kind: "rejected" });
  expect((await mockSource.walletBalances()).sol).toBeLessThan(before - 0.099);
  expect((await mockSource.ownTransfers())[0]).toMatchObject({ kind: "send", to: YOU, tx, status: "done" });
});
