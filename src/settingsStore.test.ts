// Run with `npm test` (Node >= 23 strips types natively; no test framework needed).
import assert from "node:assert/strict";
import { test } from "node:test";

import type { AppSettings } from "./SettingsView.ts";
import { SettingsStore } from "./settingsStore.ts";

const EMPTY_KEYS: AppSettings = {
  language: "auto",
  theme: "system",
  projects_dir: "",
  default_mic: true,
  default_system_audio: false,
  default_camera: false,
  countdown_secs: 3,
  auto_show_teleprompter: false,
  asr_provider: "local_whisper",
  asr_default_model: "ggml-small",
  volc_app_id: "",
  volc_access_token: "",
  volc_resource_id: "volc.bigasr.auc_turbo",
  aliyun_api_key: "",
  aliyun_model: "paraformer-v2",
  aliyun_base_url: "https://dashscope.aliyuncs.com",
};

const WITH_KEYS: AppSettings = {
  ...EMPTY_KEYS,
  projects_dir: "/Users/me/Movies",
  asr_provider: "aliyun",
  aliyun_api_key: "sk-live-key",
};

test("before settings_get resolves, a theme change must not produce a save payload", () => {
  const store = new SettingsStore(EMPTY_KEYS);
  const payload = store.savePayload({ theme: "dark" });
  assert.equal(payload, null, "saving DEFAULT_SETTINGS would wipe stored credentials");
});

test("a save merges the patch over the latest tracked state, not a stale snapshot", () => {
  const store = new SettingsStore(EMPTY_KEYS);
  store.markLoaded(WITH_KEYS);
  // User toggled the mic a moment ago; a render-scope `settings` might still be older.
  store.update({ ...store.current, default_mic: false });
  const payload = store.savePayload({ default_system_audio: true });
  assert.ok(payload);
  assert.equal(payload.aliyun_api_key, "sk-live-key");
  assert.equal(payload.projects_dir, "/Users/me/Movies");
  assert.equal(payload.default_mic, false);
  assert.equal(payload.default_system_audio, true);
});

test("a theme change after load keeps every stored credential", () => {
  const store = new SettingsStore(EMPTY_KEYS);
  store.markLoaded(WITH_KEYS);
  const payload = store.savePayload({ theme: "light" });
  assert.ok(payload);
  assert.equal(payload.theme, "light");
  assert.equal(payload.aliyun_api_key, "sk-live-key");
  assert.equal(payload.asr_provider, "aliyun");
});
