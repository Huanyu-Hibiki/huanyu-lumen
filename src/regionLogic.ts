export interface DisplayOrigin {
  displayId: number;
  ox: number;
  oy: number;
}

export interface RegionRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface WindowBox {
  window_id: number;
  pid: number;
  app_name: string;
  title: string;
  x: number;
  y: number;
  width: number;
  height: number;
  display_id?: number | null;
}

/** Reads per-display overlay coordinates from the window URL query string. */
export function parseRegionQuery(search: string): DisplayOrigin | null {
  const params = new URLSearchParams(search);
  const rawId = params.get("display_id");
  const rawOx = params.get("ox");
  const rawOy = params.get("oy");
  if (rawId === null || rawOx === null || rawOy === null) return null;
  const displayId = Number(rawId);
  const ox = Number(rawOx);
  const oy = Number(rawOy);
  if (!Number.isFinite(displayId) || !Number.isFinite(ox) || !Number.isFinite(oy)) {
    return null;
  }
  return { displayId, ox, oy };
}

/**
 * Hits a window in global logical space using this overlay's display origin.
 * When `displayId` is provided and a window carries `display_id` (Windows
 * mixed-DPI catalogs), only windows belonging to that display are matched.
 */
export function hitWindowInGlobalSpace(
  localX: number,
  localY: number,
  origin: { x: number; y: number },
  windows: readonly WindowBox[],
  displayId?: number,
): WindowBox | null {
  const gx = localX + origin.x;
  const gy = localY + origin.y;
  for (const w of windows) {
    if (displayId !== undefined && w.display_id != null && w.display_id !== displayId) {
      continue;
    }
    if (gx >= w.x && gx <= w.x + w.width && gy >= w.y && gy <= w.y + w.height) {
      return w;
    }
  }
  return null;
}

/** Builds a display-local `CaptureTarget::Region` payload for `displayId`. */
export function buildRegionPayload(
  displayId: number,
  startX: number,
  startY: number,
  endX: number,
  endY: number,
  label: string,
): {
  target: { kind: "region"; display_id: number; x: number; y: number; width: number; height: number };
  label: string;
  dims: string;
} | null {
  if (Math.hypot(endX - startX, endY - startY) < 8) return null;
  const w = Math.round(Math.abs(endX - startX));
  const h = Math.round(Math.abs(endY - startY));
  if (w < 64 || h < 64) return null;
  const x = Math.round(Math.min(startX, endX));
  const y = Math.round(Math.min(startY, endY));
  return {
    target: { kind: "region", display_id: displayId, x, y, width: w, height: h },
    label,
    dims: `${w}×${h}`,
  };
}
