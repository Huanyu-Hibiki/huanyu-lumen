import React from "react";
import ReactDOM from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { App } from "./App";
import { DragBench } from "./DragBench";
import { ProtoAB } from "./ProtoAB";
import "./styles.css";

// Measurement routes (M1-3): the shell selects by env flags surfaced
// through `proto_mode` ("ab" = A/B page, "drag" = drag-latency bench).
async function bootstrap() {
  let proto = "";
  try {
    proto = await invoke<string>("proto_mode");
  } catch {
    proto = ""; // outside the shell (plain vite dev) → normal app
  }
  const root =
    proto === "ab" ? (
      <ProtoAB />
    ) : proto === "drag" ? (
      <DragBench />
    ) : (
      <App />
    );
  ReactDOM.createRoot(document.getElementById("root")!).render(
    <React.StrictMode>{root}</React.StrictMode>,
  );
}
void bootstrap();
