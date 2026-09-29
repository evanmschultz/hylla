import "./phoneLayers.css";
import "@xterm/xterm/css/xterm.css";
import "../styles/globals.css";
import "./phoneInputs.css";

import * as React from "react";
import ReactDOM from "react-dom/client";
import { MobileApp } from "./MobileApp";
import { MobileShell } from "./MobileShell";
import { applyMobileTheme } from "./mobileTheme";
import { QuestionLinks } from "./QuestionLinks";
import { trackVisualViewport } from "./viewport";

applyMobileTheme(document.documentElement);
// App lifetime: the page never unmounts, so the listener is never released.
trackVisualViewport(document.documentElement);

// Named throw instead of a source-less TypeError from createRoot(null).
const mobileRoot = document.getElementById("mobile-root");
if (!mobileRoot) {
  throw new Error(
    "mobile bootstrap: #mobile-root missing from mobile.html — cannot mount",
  );
}

ReactDOM.createRoot(mobileRoot).render(
  <React.StrictMode>
    <MobileShell>
      <QuestionLinks />
      <MobileApp />
    </MobileShell>
  </React.StrictMode>,
);
