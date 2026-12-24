import type { AppSettings } from "./SettingsView";

/**
 * Single source of truth for "what the backend holds vs. what we last showed".
 *
 * `settings_save` replaces the *whole* object on disk (`settings.rs`), so a
 * payload built from a stale render snapshot — or from `DEFAULT_SETTINGS`
 * before `settings_get` ever resolved — silently wipes stored credentials
 * (cloud ASR keys) and every other preference (2026-12-24 review Must Fix).
 */
export class SettingsStore {
  private latest: AppSettings;
  private loaded = false;

  constructor(initial: AppSettings) {
    this.latest = initial;
  }

  get current(): AppSettings {
    return this.latest;
  }

  /** True once `settings_get` resolved (or a save round-tripped in a static preview). */
  get isLoaded(): boolean {
    return this.loaded;
  }

  /** `settings_get` resolved: the backend state is now known. */
  markLoaded(settings: AppSettings): void {
    this.latest = settings;
    this.loaded = true;
  }

  /** Track every state change (local echo or backend response). */
  update(settings: AppSettings): void {
    this.latest = settings;
  }

  /**
   * Payload for `settings_save`, or `null` when saving would be unsafe: before
   * `settings_get` resolved the only thing we hold is `DEFAULT_SETTINGS`, whose
   * empty credential fields would overwrite the user's stored keys.
   */
  savePayload(patch: Partial<AppSettings>): AppSettings | null {
    if (!this.loaded) return null;
    return { ...this.latest, ...patch };
  }
}
