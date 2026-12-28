import type { EdgeSide } from "./edgeDrag.ts";

export type ZoomOrigin = "semantic_auto" | "user_manual";

export interface SegmentView {
  id: string;
  kind: string;
  label?: string;
  origin?: ZoomOrigin;
  timeline_x_us: number;
  timeline_w_us: number;
  speed: number;
}

export interface TrackView {
  id: string;
  kind: string;
  segments: SegmentView[];
}

export interface IrMaterial {
  duration_us?: number;
}

export interface IrSegment {
  id: string;
  material_id?: string;
  source?: [number, number];
  speed?: number;
  anchor?: {
    kind?: string;
    material_id?: string;
    source?: [number, number];
  };
}

export interface IrTrack {
  id: string;
  kind: string;
  segments: IrSegment[];
}

export interface TimelineStateJson {
  ir?: {
    canvas?: { fps?: number };
    materials?: Record<string, IrMaterial>;
    tracks?: IrTrack[];
  };
  tracks: TrackView[];
  duration_us: number;
  undo_depth: number;
  can_redo: boolean;
}

export interface SelectedSegment {
  id: string;
  trackKind: string;
  speed: number;
  origin?: ZoomOrigin;
}

export interface ResizePreview {
  id: string;
  trackKind: "subtitle" | "step";
  timelineXUs: number;
  timelineWUs: number;
  source: [number, number];
  edge: EdgeSide;
}

export interface HoveredSegment {
  id: string;
  edge: EdgeSide | null;
}

export const PPS = 100;
export const HEADER_W = 52;
export const CHAPTER_H = 22;
export const RULER_H = 22;
export const TRACK_H = 28;
export const DRAG_THRESHOLD_PX = 4;
export const EDGE_HIT_PX = 6;
export const SNAP_PX = 8;
export const MIN_CUE_DURATION_US = 100_000;
export const SPEED_OPTIONS = [0.5, 1, 1.5, 2];
export const IDLE_TRACK_KINDS = ["main_video", "audio", "zoom", "subtitle"] as const;
