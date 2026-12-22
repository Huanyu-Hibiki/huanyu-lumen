export type Lang = "zh-CN" | "en";

const STRINGS = {
  "zh-CN": {
    appTitle: "huanyu-lumen · 智能录屏剪辑器",
    channelStatus: "预览通道：子 HWND（E5' a1）",
    awaitingDecoder: "解码引擎将于 M1-2 接入——当前预览显示画布底色",
  },
  en: {
    appTitle: "huanyu-lumen · Semantic Screen Studio",
    channelStatus: "Preview channel: child HWND (E5' a1)",
    awaitingDecoder: "Decoder engine lands in M1-2 — preview shows the canvas background",
  },
} as const;

export type StringKey = keyof (typeof STRINGS)["zh-CN"];

export function detectLang(): Lang {
  return navigator.language.toLowerCase().startsWith("zh") ? "zh-CN" : "en";
}

export function t(lang: Lang, key: StringKey): string {
  return STRINGS[lang][key];
}
