export type Lang = "zh-CN" | "en";

const STRINGS = {
  "zh-CN": {
    appTitle: "huanyu-lumen · 智能录屏剪辑器",
    channelStatus: "预览通道：子 HWND（E5' a1）",
    awaitingDecoder: "解码引擎将于 M1-2 接入——当前预览显示画布底色",
    timelineTitle: "时间轴",
    splitBtn: "播放头拆分",
    deleteBtn: "删除（波纹）",
    undoBtn: "撤销",
    redoBtn: "重做",
    selectedLabel: "已选",
    selectHint: "点击片段以选择",
    dragHint: "拖拽片段以重排（8px 磁吸）",
    moveLatency: "重排延迟",
    panelTitle: "字幕 · 文字稿",
    noSubtitles: "暂无字幕 cue",
    saveBtn: "保存",
    cancelBtn: "取消",
  },
  en: {
    appTitle: "huanyu-lumen · Semantic Screen Studio",
    channelStatus: "Preview channel: child HWND (E5' a1)",
    awaitingDecoder: "Decoder engine lands in M1-2 — preview shows the canvas background",
    timelineTitle: "Timeline",
    splitBtn: "Split at playhead",
    deleteBtn: "Delete (ripple)",
    undoBtn: "Undo",
    redoBtn: "Redo",
    selectedLabel: "Selected",
    selectHint: "Click a clip to select it",
    dragHint: "Drag clips to reorder (8 px magnet)",
    moveLatency: "Move latency",
    panelTitle: "Subtitles · Transcript",
    noSubtitles: "No subtitle cues",
    saveBtn: "Save",
    cancelBtn: "Cancel",
  },
} as const;

export type StringKey = keyof (typeof STRINGS)["zh-CN"];

export function detectLang(): Lang {
  return navigator.language.toLowerCase().startsWith("zh") ? "zh-CN" : "en";
}

export function t(lang: Lang, key: StringKey): string {
  return STRINGS[lang][key];
}
