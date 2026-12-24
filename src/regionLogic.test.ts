import assert from "node:assert/strict";
import { test } from "node:test";
import {
  buildRegionPayload,
  hitWindowInGlobalSpace,
  parseRegionQuery,
} from "./regionLogic.ts";

test("parses negative-origin external display coordinates from overlay URL", () => {
  const parsed = parseRegionQuery("?mode=region&display_id=3&ox=-532&oy=-1440&dw=2560&dh=1440");
  assert.deepEqual(parsed, { displayId: 3, ox: -532, oy: -1440 });
  assert.equal(parseRegionQuery("?mode=region"), null);
});

test("window hit test and region payload preserve secondary display ID and negative origin", () => {
  const windows = [
    { window_id: 77, pid: 100, app_name: "Orca", title: "Secondary", x: -400, y: -1200, width: 1000, height: 700 },
  ];
  const hit = hitWindowInGlobalSpace(200, 300, { x: -532, y: -1440 }, windows);
  assert.equal(hit?.window_id, 77);
  assert.equal(hitWindowInGlobalSpace(200, 300, { x: 0, y: 0 }, windows), null);

  const payload = buildRegionPayload(3, 500, 400, 100, 100, "Region");
  assert.deepEqual(payload, {
    target: { kind: "region", display_id: 3, x: 100, y: 100, width: 400, height: 300 },
    label: "Region",
    dims: "400×300",
  });
  assert.equal(buildRegionPayload(3, 10, 10, 40, 40, "Region"), null);
});

test("mixed-DPI Windows overlays isolate window hits by display_id despite overlapping logical origins", () => {
  // Primary: 1920x1080 @ 100% (ox=0), Secondary: 3840x2160 @ 200% (phys_x=1920 -> ox=960)
  const windows = [
    { window_id: 1, pid: 10, app_name: "Editor", title: "Main", x: 1100, y: 100, width: 600, height: 500, display_id: 1 },
    { window_id: 2, pid: 20, app_name: "Browser", title: "Secondary", x: 1160, y: 100, width: 800, height: 600, display_id: 2 },
  ];
  // Hover on secondary at localX=200 (gx=960+200=1160) must hit ONLY display 2's window.
  assert.equal(hitWindowInGlobalSpace(200, 200, { x: 960, y: 0 }, windows, 2)?.window_id, 2);
  // Hover on primary at localX=1200 (gx=1200) must hit ONLY display 1's window.
  assert.equal(hitWindowInGlobalSpace(1200, 200, { x: 0, y: 0 }, windows, 1)?.window_id, 1);
});
