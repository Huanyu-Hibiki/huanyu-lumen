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
