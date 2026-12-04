import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { I18nProvider } from "./I18nProvider";
import { PolicyGuardProvider } from "./PolicyGuard";
import "./index.css";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <I18nProvider>
      <PolicyGuardProvider>
        <App />
      </PolicyGuardProvider>
    </I18nProvider>
  </React.StrictMode>,
);
