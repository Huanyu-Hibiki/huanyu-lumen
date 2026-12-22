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
    asrSectionTitle: "本地语音转写 (Whisper)",
    asrBackendLabel: "引擎",
    asrEngineUnavailable: "未检测到 whisper-cli（可设置 LUMEN_WHISPER_CLI）",
    asrTranscribeBtn: "本地转写",
    asrCancelBtn: "取消转写",
    asrModelsToggle: "模型管理",
    asrModelsHide: "收起模型",
    asrDefaultBadge: "默认",
    asrModelInstalled: "已就绪",
    asrModelMissing: "未安装",
    asrDownloadBtn: "下载",
    asrCancelDownloadBtn: "取消",
    asrRemoveBtn: "移除",
    asrImportPlaceholder: "离线模型文件路径 (.bin)",
    asrImportBtn: "离线导入",
    asrStageLoading: "读取音频…",
    asrStageResampling: "重采样至 16 kHz…",
    asrStageTranscribing: "Whisper 转写中…",
    asrStageValidating: "校验时间戳…",
    asrStatusCompleted: "转写完成，已更新字幕",
    asrStatusCancelled: "已取消转写",
    asrStatusFailed: "转写失败",
    asrDownloadFailed: "下载失败",
    asrModelImported: "模型已校验并导入",
    asrNoLlmNote: "纯本地识别 · 无云端或 LLM 密钥",
    calibrateBtn: "屏幕词表校准",
    calibrateResult: "命中校准",
    calibrateNone: "未发现需校准术语",
    acceptFixBtn: "接受",
    revertFixBtn: "还原",
    splitCueBtn: "拆分",
    mergeNextBtn: "合并下句",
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
    asrSectionTitle: "Local transcription (Whisper)",
    asrBackendLabel: "Engine",
    asrEngineUnavailable: "whisper-cli not found (set LUMEN_WHISPER_CLI)",
    asrTranscribeBtn: "Transcribe locally",
    asrCancelBtn: "Cancel transcription",
    asrModelsToggle: "Models",
    asrModelsHide: "Hide models",
    asrDefaultBadge: "Default",
    asrModelInstalled: "Installed",
    asrModelMissing: "Not installed",
    asrDownloadBtn: "Download",
    asrCancelDownloadBtn: "Cancel",
    asrRemoveBtn: "Remove",
    asrImportPlaceholder: "Offline model file path (.bin)",
    asrImportBtn: "Import offline",
    asrStageLoading: "Loading audio…",
    asrStageResampling: "Resampling to 16 kHz…",
    asrStageTranscribing: "Transcribing with Whisper…",
    asrStageValidating: "Validating timestamps…",
    asrStatusCompleted: "Transcription applied to subtitles",
    asrStatusCancelled: "Transcription cancelled",
    asrStatusFailed: "Transcription failed",
    asrDownloadFailed: "Download failed",
    asrModelImported: "Model verified and imported",
    asrNoLlmNote: "100% local ASR · no cloud or LLM keys",
    calibrateBtn: "Calibrate terms",
    calibrateResult: "Suggestions",
    calibrateNone: "No term mismatches found",
    acceptFixBtn: "Accept",
    revertFixBtn: "Revert",
    splitCueBtn: "Split",
    mergeNextBtn: "Merge next",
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
