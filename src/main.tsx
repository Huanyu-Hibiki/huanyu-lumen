import React from "react";
import ReactDOM from "react-dom/client";
import { App } from "./App";
import { RecordingHud } from "./RecordingHud";
import { RegionSelector } from "./RegionSelector";
import { Teleprompter } from "./Teleprompter";
import { WebcamBubble } from "./WebcamBubble";
import "./styles.css";

const mode = new URLSearchParams(window.location.search).get("mode");

const view =
  mode === "teleprompter" ? (
    <Teleprompter />
  ) : mode === "hud" ? (
    <RecordingHud />
  ) : mode === "webcam" ? (
    <WebcamBubble />
  ) : mode === "region" ? (
    <RegionSelector />
  ) : (
    <App />
  );

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>{view}</React.StrictMode>,
);
