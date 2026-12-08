import { describe, expect, test } from "bun:test";
import { followResizedEdge, undoCollisionPush } from "@/board/splitter";

const left = { i: "a", x: 0, y: 0, w: 6, h: 10 };
const right = { i: "b", x: 6, y: 0, w: 6, h: 10 };
const below = { i: "c", x: 0, y: 10, w: 12, h: 5 };

describe("followResizedEdge", () => {
  test("right neighbour shrinks when the left widget grows its east edge", () => {
    expect(followResizedEdge(left, { ...left, w: 8 }, right)).toMatchObject({ x: 8, w: 4 });
  });

  test("left neighbour grows when the right widget shrinks from its west edge", () => {
    expect(followResizedEdge(right, { ...right, x: 8, w: 4 }, left)).toMatchObject({ x: 0, w: 8 });
  });

  test("neighbour below follows the south edge", () => {
    expect(followResizedEdge(left, { ...left, h: 12 }, below)).toMatchObject({ y: 12, h: 3 });
  });

  test("neighbour stays put rather than go below its min size", () => {
    expect(followResizedEdge(left, { ...left, w: 11 }, { ...right, minW: 3 })).toEqual({ ...right, minW: 3 });
  });

  test("widening the ticket west: RGL's shove is undone, left neighbour shrinks, chart above untouched", () => {
    const chart = { i: "chart", x: 3, y: 0, w: 6, h: 15 };
    const positions = { i: "pos", x: 0, y: 15, w: 8, h: 7 };
    const ticket = { i: "ticket", x: 8, y: 15, w: 4, h: 14 };
    const shoved = { ...ticket, x: 6, w: 6, y: 22 };
    const resized = undoCollisionPush(ticket, shoved);
    expect(resized).toMatchObject({ x: 6, y: 15, w: 6, h: 14 });
    expect(followResizedEdge(ticket, resized, positions)).toMatchObject({ x: 0, y: 15, w: 6 });
    expect(followResizedEdge(ticket, resized, chart)).toEqual(chart);
  });

  test("a north-edge resize keeps its new top", () => {
    const resized = { ...below, y: 8, h: 7 };
    expect(undoCollisionPush(below, resized)).toEqual(resized);
  });

  test("widgets not touching the edge are untouched", () => {
    const far = { i: "d", x: 0, y: 30, w: 4, h: 4 };
    expect(followResizedEdge(left, { ...left, w: 8 }, far)).toBe(far);
  });
});
