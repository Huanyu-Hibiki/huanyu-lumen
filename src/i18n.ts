export type Lang = "zh-CN" | "en";

const STRINGS = {
  "zh-CN": {
    appTitle: "huanyu-lumen · 智能录屏剪辑器",
    playBtn: "播放",
    pauseBtn: "暂停",
    splitBtn: "播放头拆分",
    deleteBtn: "删除（波纹）",
    speedLabel: "倍速",
    undoBtn: "撤销",
    redoBtn: "重做",
    selectedLabel: "已选",
    dragHint: "拖拽主轨片段以重排（8px 磁吸），点击标尺跳转",
    panelTitle: "字幕 · 文字稿",
    noSubtitles: "暂无字幕",
    saveBtn: "保存",
    cancelBtn: "取消",
    cameraLayoutLabel: "镜头布局",
    layoutPipAuto: "画中画（自动避让）",
    layoutPipFixed: "画中画（固定角）",
    layoutFullscreen: "纯人像全屏",
    layoutHidden: "隐藏人像",
    exportMp4Btn: "导出 MP4",
    exportSrtBtn: "导出 SRT",
    exportingStatus: "导出中…",
    exportDoneStatus: "已导出",
    exportFailedStatus: "导出失败",
    canvasMarqueeHint: "在预览画面拖拽框选可新增手动缩放（已锁定）",
    trackMainVideo: "主画面",
    trackCamera: "人像",
    trackAudio: "音频",
    trackZoom: "缩放",
    trackSubtitle: "字幕",
    trackStep: "步骤",
  },
  en: {
    appTitle: "huanyu-lumen · Semantic Screen Studio",
    playBtn: "Play",
    pauseBtn: "Pause",
    splitBtn: "Split at playhead",
    deleteBtn: "Delete (ripple)",
    speedLabel: "Speed",
    undoBtn: "Undo",
    redoBtn: "Redo",
    selectedLabel: "Selected",
    dragHint: "Drag main segments to reorder (8 px magnet), click ruler to seek",
    panelTitle: "Subtitles · Transcript",
    noSubtitles: "No subtitle cues",
    saveBtn: "Save",
    cancelBtn: "Cancel",
    cameraLayoutLabel: "Camera",
    layoutPipAuto: "PiP (auto-avoid)",
    layoutPipFixed: "PiP (fixed)",
    layoutFullscreen: "Fullscreen",
    layoutHidden: "Hidden",
    exportMp4Btn: "Export MP4",
    exportSrtBtn: "Export SRT",
    exportingStatus: "Exporting…",
    exportDoneStatus: "Exported",
    exportFailedStatus: "Export failed",
    canvasMarqueeHint: "Drag on the preview slot to add a manual zoom cue (locked)",
    trackMainVideo: "Main",
    trackCamera: "Camera",
    trackAudio: "Audio",
    trackZoom: "Zoom",
    trackSubtitle: "Subtitle",
    trackStep: "Steps",
  },
} as const;

export type StringKey = keyof (typeof STRINGS)["zh-CN"];

export function detectLang(): Lang {
  return navigator.language.toLowerCase().startsWith("zh") ? "zh-CN" : "en";
}

export function t(lang: Lang, key: StringKey): string {
  return STRINGS[lang][key];
}

export function trackLabel(lang: Lang, kind: string): string {
  switch (kind) {
    case "main_video":
      return t(lang, "trackMainVideo");
    case "camera":
      return t(lang, "trackCamera");
    case "audio":
      return t(lang, "trackAudio");
    case "zoom":
      return t(lang, "trackZoom");
    case "subtitle":
      return t(lang, "trackSubtitle");
    case "step":
      return t(lang, "trackStep");
    default:
      return kind;
  }
}
