import "./phoneLayers.css";
import "@xterm/xterm/css/xterm.css";
import "../styles/globals.css";
import "./phoneInputs.css";
import "./phoneSelect.css";

import { startDeviceDrafts } from "@/lib/fieldDraft";
import { createHyllaClient } from "@/lib/hylla";
import * as React from "react";
import ReactDOM from "react-dom/client";
import { MobileApp } from "./MobileApp";
import { MobileShell } from "./MobileShell";
import { applyMobileTheme } from "./mobileTheme";
import { type CameraOffer, QuestionLinks } from "./QuestionLinks";
import { keepSelectionDrag } from "./selectionDrag";
import { trackVisualViewport } from "./viewport";

applyMobileTheme(document.documentElement);
// App lifetime: the page never unmounts, so the listeners are never released.
trackVisualViewport(document.documentElement);
keepSelectionDrag(window);
// The desktop's App mounts here over the link, and every box in it keeps its
// words in this phone's own recovery store (`hylla_recovery_*` stay on the
// phone): installed before anything mounts, so no box finds it missing.
startDeviceDrafts(createHyllaClient());

// Named throw instead of a source-less TypeError from createRoot(null).
const mobileRoot = document.getElementById("mobile-root");
if (!mobileRoot) {
  throw new Error(
    "mobile bootstrap: #mobile-root missing from mobile.html — cannot mount",
  );
}

function Phone(): React.ReactElement {
  const [offer, setOffer] = React.useState<CameraOffer | null>(null);
  return (
    <MobileShell>
      <QuestionLinks onPair={setOffer} />
      <MobileApp
        cameraOffer={offer}
        clearCameraOffer={(handle) =>
          setOffer((old) => (old?.handle === handle ? null : old))
        }
      />
    </MobileShell>
  );
}

ReactDOM.createRoot(mobileRoot).render(
  <React.StrictMode>
    <Phone />
  </React.StrictMode>,
);
