import { expect, test } from "bun:test";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { initSource, source } from "@/data/source";
import { extraLamports, refreshSwapProtection, setSwapProtection, useSwapProtection } from "@/store/swapProtection";
import { RpcRow } from "@/overlays/settings/sections/RpcRow";

await initSource("mock");

test("protection is off at first; when on, the tip replaces the priority fee in what a swap may cost", async () => {
  await refreshSwapProtection();
  expect(useSwapProtection.getState().tip).toBeNull();
  await setSwapProtection(200_000);
  expect(useSwapProtection.getState().tip).toBe(200_000);
  expect(extraLamports({ level: "auto", maxLamports: 5 }, 200_000)).toBe(200_000);
  await expect(source.spotProtectionSet(1)).rejects.toMatchObject({ code: "tip_invalid" });
  await setSwapProtection(null);
});

test("an own RPC is tested, masked and can be reset", async () => {
  for (const bad of ["http://rpc.example.com", "rpc", "https://api.devnet.solana.com"]) await expect(source.rpcSet(bad)).rejects.toMatchObject({ code: "rpc_address" });
  expect(await source.rpcSet("https://rpc.example.com/?api-key=SECRET")).toEqual({ address: "rpc.example.com/••••" });
  expect((await source.rpcReset()).address).toBeNull();
  expect(renderToStaticMarkup(createElement(RpcRow))).toContain("Desk&#x27;s own is in use");
});
