import React from "react";
import ReactDOM from "react-dom/client";
import { AppearanceProvider } from "./appearance";
import App from "./App";
import "./styles.css";

if (window.location.hash === "#orb-panel") document.documentElement.classList.add("orb-panel");

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <AppearanceProvider>
      <App />
    </AppearanceProvider>
  </React.StrictMode>
);
