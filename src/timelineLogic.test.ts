import assert from "node:assert/strict";
import { test } from "node:test";
import {
  computeAutoScrollLeft,
  computeResizedSourceRange,
  createDragState,
  createGenerationGuard,
  fmtFrameTimecode,
  hitTestSegmentEdge,
  readCanvasPalette,
  snapTimelineUs,
  sourceRangeToTimelineRange,
  stepFrameUs,
  timelineUsToSourceUs,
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

test("hitTestSegmentEdge detects left/right handles and shrinks edge zone on narrow cues", () => {
  // Normal wide segment: [100, 180], default edgePx = 6
  assert.equal(hitTestSegmentEdge(99, 100, 80), null);
  assert.equal(hitTestSegmentEdge(100, 100, 80), "left");
  assert.equal(hitTestSegmentEdge(106, 100, 80), "left");
  assert.equal(hitTestSegmentEdge(140, 100, 80), null);
  assert.equal(hitTestSegmentEdge(174, 100, 80), "right");
  assert.equal(hitTestSegmentEdge(180, 100, 80), "right");
  assert.equal(hitTestSegmentEdge(181, 100, 80), null);

  // Narrow segment (w=16): shrinks proportionally so center remains clickable
  assert.equal(hitTestSegmentEdge(101, 100, 16), "left");
  assert.equal(hitTestSegmentEdge(108, 100, 16), null);
  assert.equal(hitTestSegmentEdge(115, 100, 16), "right");

  // Very narrow segment (w=10)
  assert.equal(hitTestSegmentEdge(101, 100, 10), "left");
  assert.equal(hitTestSegmentEdge(105, 100, 10), null);
  assert.equal(hitTestSegmentEdge(109, 100, 10), "right");

  // Tiny segment (w=3): click-select only, no resize handle
  assert.equal(hitTestSegmentEdge(101, 100, 3), null);
});

test("snapTimelineUs magnetically snaps within snapPx threshold and picks nearest target", () => {
  // At pps=100, snapPx=8 => 80_000 us window
  assert.equal(snapTimelineUs(2_050_000, [2_000_000], 100, 8), 2_000_000);
  assert.equal(snapTimelineUs(2_120_000, [2_000_000], 100, 8), 2_120_000);
  assert.equal(snapTimelineUs(2_010_000, [1_980_000, 2_060_000], 100, 8), 1_980_000);
  assert.equal(snapTimelineUs(2_010_000, [], 100, 8), 2_010_000);
  assert.equal(snapTimelineUs(2_010_000, [2_000_000], 0, 8), 2_010_000);
});

test("timelineUsToSourceUs mirrors Rust projection across split and variable-speed segments", () => {
  // 0.5x single segment: source [0, 2s] spans timeline [0, 4s]
  const slowSeg = [{ source: [0, 2_000_000] as [number, number], speed: 0.5 }];
  assert.equal(timelineUsToSourceUs(slowSeg, 2_000_000), 1_000_000);
  assert.equal(timelineUsToSourceUs(slowSeg, 4_000_000), 2_000_000);

  // Split + variable speed:
  // seg0: [0, 4s] @ 2.0x -> timeline [0, 2s]
  // seg1: [6s, 8s] @ 0.5x -> timeline [2s, 6s]
  const split = [
    { source: [0, 4_000_000] as [number, number], speed: 2.0 },
    { source: [6_000_000, 8_000_000] as [number, number], speed: 0.5 },
  ];
  assert.equal(timelineUsToSourceUs(split, 1_000_000), 2_000_000);
  // Boundary resolves to seg1 start (half-open [start, end) except last segment)
  assert.equal(timelineUsToSourceUs(split, 2_000_000), 6_000_000);
  assert.equal(timelineUsToSourceUs(split, 4_000_000), 7_000_000);
  assert.equal(timelineUsToSourceUs(split, 6_000_000), 8_000_000);
  // Out of bounds returns null
  assert.equal(timelineUsToSourceUs(split, -100_000), null);
  assert.equal(timelineUsToSourceUs(split, 6_500_000), null);
  // Clamps to [0, materialDurationUs] when provided
  assert.equal(timelineUsToSourceUs(split, 6_000_000, 7_500_000), 7_500_000);

  // Reverse projection round-trips cleanly for preview rendering
  assert.deepEqual(sourceRangeToTimelineRange(split, [2_000_000, 7_000_000]), [1_000_000, 4_000_000]);
});

test("computeResizedSourceRange clamps neighbors, min duration, inversion, negative, and material bounds", () => {
  // seg0: [0, 4s] @ 2.0x -> tl [0, 2s]
  // seg1: [4s, 8s] @ 0.5x -> tl [2s, 10s]
  const media = [
    { source: [0, 4_000_000] as [number, number], speed: 2.0 },
    { source: [4_000_000, 8_000_000] as [number, number], speed: 0.5 },
  ];
  const matDur = 8_000_000;

  // Normal left drag into 2.0x segment (tl 1s -> source 2s)
  assert.deepEqual(
    computeResizedSourceRange("left", [3_000_000, 5_000_000], 1_000_000, media, {}, 100_000, matDur),
    [2_000_000, 5_000_000],
  );
  // Normal right drag inside 0.5x segment (tl 6s -> source 6s)
  assert.deepEqual(
    computeResizedSourceRange("right", [4_000_000, 5_000_000], 6_000_000, media, {}, 100_000, matDur),
    [4_000_000, 6_000_000],
  );
  // Left neighbor clamp
  assert.deepEqual(
    computeResizedSourceRange("left", [3_000_000, 5_000_000], 500_000, media, { minStart: 2_400_000 }, 100_000, matDur),
    [2_400_000, 5_000_000],
  );
  // Right neighbor clamp
  assert.deepEqual(
    computeResizedSourceRange("right", [4_000_000, 5_000_000], 9_000_000, media, { maxEnd: 5_800_000 }, 100_000, matDur),
    [4_000_000, 5_800_000],
  );
  // Minimum duration clamp & inversion prevention on left drag
  assert.deepEqual(
    computeResizedSourceRange("left", [4_000_000, 5_000_000], 8_000_000, media, {}, 100_000, matDur),
    [4_900_000, 5_000_000],
  );
  // Minimum duration clamp & inversion prevention on right drag
  assert.deepEqual(
    computeResizedSourceRange("right", [4_000_000, 5_000_000], 1_000_000, media, {}, 100_000, matDur),
    [4_000_000, 4_100_000],
  );
  // Negative proposed timeline clamps to 0
  assert.deepEqual(
    computeResizedSourceRange("left", [2_000_000, 3_000_000], -500_000, media, {}, 100_000, matDur),
    [0, 3_000_000],
  );
  // Beyond material duration clamps to materialDurationUs
  const shortMatDur = 7_500_000;
  assert.deepEqual(
    computeResizedSourceRange("right", [4_000_000, 5_000_000], 20_000_000, media, {}, 100_000, shortMatDur),
    [4_000_000, 7_500_000],
  );
  // Tightly sandwiched cue smaller than minDurationUs never overlaps or inverts
  assert.deepEqual(
    computeResizedSourceRange(
      "right",
      [4_000_000, 4_050_000],
      6_000_000,
      media,
      { minStart: 4_000_000, maxEnd: 4_050_000 },
      100_000,
      matDur,
    ),
    [4_000_000, 4_050_000],
  );
});
