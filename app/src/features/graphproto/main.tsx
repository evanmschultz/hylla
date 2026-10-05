import "../../styles/globals.css";
import "./graphproto.css";

import { ThemeProvider } from "@/modules/theme";
import ReactDOM from "react-dom/client";
import { GraphProtoPage } from "./GraphProtoPage";

ReactDOM.createRoot(
  document.getElementById("graphproto-root") as HTMLElement,
).render(
  <ThemeProvider>
    <GraphProtoPage />
  </ThemeProvider>,
);
