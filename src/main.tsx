import React from "react";
import ReactDOM from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { App } from "./App";
import { ProtoAB } from "./ProtoAB";
import "./styles.css";

// M1-3 slice 2: the prototype A/B route is selected by the shell
// (`LUMEN_PROTO_AB=1` → proto_mode returns "ab"); the normal shell renders
// otherwise.
async function bootstrap() {
  let proto = "";
  try {
    proto = await invoke<string>("proto_mode");
  } catch {
    proto = ""; // outside the shell (plain vite dev) → normal app
  }
  const root = (
    <React.StrictMode>
      {proto === "ab" ? <ProtoAB /> : <App />}
    </React.StrictMode>
  );
  ReactDOM.createRoot(document.getElementById("root")!).render(root);
}
void bootstrap();
