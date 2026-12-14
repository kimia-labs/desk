import { expect, test } from "bun:test";
import { startPoll } from "./usePoll";

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

function fakeDoc() {
  const target = new EventTarget();
  return Object.assign(target, {
    hidden: false,
    show(hidden: boolean) {
      this.hidden = hidden;
      target.dispatchEvent(new Event("visibilitychange"));
    },
  });
}

test("polls at once, then every interval; pauses while hidden and catches up when shown", async () => {
  const doc = fakeDoc();
  let calls = 0;
  const stop = startPoll(async () => void calls++, 20, doc);
  expect(calls).toBe(1);
  await sleep(50);
  expect(calls).toBe(3);
  doc.show(true);
  await sleep(60);
  expect(calls).toBe(3);
  doc.show(false);
  expect(calls).toBe(4);
  stop();
  await sleep(50);
  expect(calls).toBe(4);
});

test("a failing call keeps the poll going", async () => {
  let calls = 0;
  const stop = startPoll(async () => {
    calls++;
    throw new Error("boom");
  }, 10, fakeDoc());
  await sleep(35);
  stop();
  expect(calls).toBeGreaterThanOrEqual(3);
});
