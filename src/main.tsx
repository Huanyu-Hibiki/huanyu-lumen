import React from "react";
import ReactDOM from "react-dom/client";
import { App } from "./App";
import { Teleprompter } from "./Teleprompter";
import "./styles.css";

const isTeleprompter =
  new URLSearchParams(window.location.search).get("mode") === "teleprompter";

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>{isTeleprompter ? <Teleprompter /> : <App />}</React.StrictMode>,
);
