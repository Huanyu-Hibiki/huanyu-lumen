import assert from "node:assert/strict";
import { test } from "node:test";
import {
  computeAutoScrollLeft,
  createDragState,
  createGenerationGuard,
  fmtFrameTimecode,
  readCanvasPalette,
  stepFrameUs,
} from "./timelineLogic.ts";

test("auto-scroll keeps playhead inside the visible timeline band", () => {
  // Viewport 800px, header 52px, PPS 100 -> visible end is ~7.48s at scrollLeft=0.
  assert.equal(computeAutoScrollLeft(2_000_000, 0, 800, 52, 100), null);
  const scrolledRight = computeAutoScrollLeft(9_000_000, 0, 800, 52, 100);
  assert.ok(scrolledRight !== null && scrolledRight > 0);
  // Playhead moved back left of visible window snaps left cleanly.
  const scrolledLeft = computeAutoScrollLeft(1_000_000, 600, 800, 52, 100);
  assert.equal(scrolledLeft, 60);
});

test("drag state clears cleanly when cancelled outside the canvas", () => {
  const drag = createDragState<{ id: string }>();
  drag.start({ id: "seg_0" });
  drag.cancel();
  assert.equal(drag.take(), null);
  drag.start({ id: "seg_1" });
  assert.deepEqual(drag.take(), { id: "seg_1" });
  assert.equal(drag.current(), null);
});

test("generation guard discards stale out-of-order annotation responses", () => {
  const guard = createGenerationGuard();
  const slow = guard.next();
  const fast = guard.next();
  assert.equal(guard.isCurrent(slow), false);
  assert.equal(guard.isCurrent(fast), true);
});

test("canvas palette reads CSS variables and frame stepping stays drift-free", () => {
  const pal = readCanvasPalette("light", (k) => (k === "--canvas-playhead" ? "#123456" : ""));
  assert.equal(pal.playhead, "#123456");
  assert.equal(fmtFrameTimecode(1_000_000, 60), "00:00:01:00");
  let pos = 0;
  for (let i = 0; i < 60; i += 1) pos = stepFrameUs(pos, 5_000_000, 60, 1);
  assert.equal(pos, 1_000_000);
});
