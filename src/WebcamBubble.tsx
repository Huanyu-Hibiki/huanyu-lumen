import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useState } from "react";
import { t } from "./i18n";
import { useTheme } from "./theme";
import { useAppLanguage } from "./useAppLanguage";

export function WebcamBubble() {
  useTheme();
  const lang = useAppLanguage();
  const [mirror, setMirror] = useState(true);
  const [status, setStatus] = useState<"loading" | "live" | "recording" | "unavailable">("loading");
  const [cameraBusy, setCameraBusy] = useState(false);
  const videoRef = useRef<HTMLVideoElement>(null);

  useEffect(() => {
    let disposed = false;
    const unsubs: (() => void)[] = [];
    void listen<{ enable_camera?: boolean }>("capture_started", (ev) => {
      if (disposed) return;
      if (ev.payload?.enable_camera) setCameraBusy(true);
    })
      .then((fn) => {
        if (disposed) fn();
        else unsubs.push(fn);
      })
      .catch(() => {});
    void listen("capture_stopped", () => {
      if (!disposed) setCameraBusy(false);
    })
      .then((fn) => {
        if (disposed) fn();
        else unsubs.push(fn);
      })
      .catch(() => {});
    return () => {
      disposed = true;
      for (const fn of unsubs) fn();
    };
  }, []);

  useEffect(() => {
    if (cameraBusy) {
      setStatus("recording");
      if (videoRef.current) videoRef.current.srcObject = null;
      return;
    }
    let active = true;
    let stream: MediaStream | null = null;
    if (!navigator.mediaDevices || !navigator.mediaDevices.getUserMedia) {
      setStatus("unavailable");
      return;
    }
    setStatus("loading");
    navigator.mediaDevices
      .getUserMedia({
        video: {
          width: { ideal: 640 },
          height: { ideal: 640 },
          facingMode: "user",
        },
        audio: false,
      })
      .then((s) => {
        if (!active) {
          s.getTracks().forEach((tr) => tr.stop());
          return;
        }
        stream = s;
        if (videoRef.current) {
          videoRef.current.srcObject = s;
          void videoRef.current.play().catch(() => {});
        }
        setStatus("live");
      })
      .catch(() => {
        if (active) setStatus("unavailable");
      });

    return () => {
      active = false;
      if (stream) {
        stream.getTracks().forEach((tr) => tr.stop());
      }
    };
  }, [cameraBusy]);

  const closeBubble = () => {
    void invoke("hud_set_webcam", { open: false }).catch(() => {});
  };

  return (
    <div className="webcam-root">
      <div className="webcam-circle" data-tauri-drag-region>
        <video
          ref={videoRef}
          className={`webcam-video${mirror ? " mirrored" : ""}${status === "live" ? " visible" : ""}`}
          autoPlay
          playsInline
          muted
        />
        {status !== "live" && (
          <div className="webcam-fallback" data-tauri-drag-region>
            <svg width="48" height="48" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.4" aria-hidden="true">
              <circle cx="12" cy="8.5" r="3.6" />
              <path d="M5 19.5a7 7 0 0 1 14 0" />
            </svg>
            <span className="webcam-fallback-label">
              {status === "recording"
                ? t(lang, "webcamRecordingCamera")
                : status === "loading"
                  ? t(lang, "webcamStarting")
                  : t(lang, "webcamUnavailable")}
            </span>
          </div>
        )}
        <div className="webcam-actions">
          <button
            type="button"
            className="webcam-action-btn"
            aria-label={t(lang, "teleprompterMirrorLabel")}
            title={t(lang, "teleprompterMirrorLabel")}
            onClick={() => setMirror((m) => !m)}
          >
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
              <path d="M8 7l-5 5 5 5M16 7l5 5-5 5M12 4v16" />
            </svg>
          </button>
          <button
            type="button"
            className="webcam-action-btn"
            aria-label={t(lang, "teleprompterCloseBtn")}
            title={t(lang, "teleprompterCloseBtn")}
            onClick={closeBubble}
          >
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
              <path d="M6 6l12 12M18 6L6 18" />
            </svg>
          </button>
        </div>
      </div>
    </div>
  );
}
