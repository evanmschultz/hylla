import "@xterm/xterm/css/xterm.css";
import "../styles/globals.css";

import * as React from "react";
import ReactDOM from "react-dom/client";
import { MobileApp } from "./MobileApp";

// Named throw instead of a source-less TypeError from createRoot(null).
const mobileRoot = document.getElementById("mobile-root");
if (!mobileRoot) {
  throw new Error(
    "mobile bootstrap: #mobile-root missing from mobile.html — cannot mount",
  );
}

ReactDOM.createRoot(mobileRoot).render(
  <React.StrictMode>
    <MobileApp />
  </React.StrictMode>,
);
