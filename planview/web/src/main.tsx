import "./styles/globals.css";

import * as React from "react";
import ReactDOM from "react-dom/client";
import { App } from "./plan/App";

const root = document.getElementById("root");
if (!root) throw new Error("index.html has no #root to mount into");

// StrictMode ON, as in app/src/features/graph/main.tsx: the WebGL renderer
// must survive React's double mount.
ReactDOM.createRoot(root).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
