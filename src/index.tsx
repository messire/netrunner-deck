/* @refresh reload */
import { ErrorBoundary } from "solid-js";
import { render } from "solid-js/web";
// First: the theme's tokens are on the document before anything renders.
import { onThemeApplied } from "./theme/engine";
import { DEFAULT_THEME, registry } from "./theme/registry";
import { followThemeNative, windowColour } from "./theme/native";
import { setWindowBackground } from "./tauri";
import "@xterm/xterm/css/xterm.css";
import "./styles.css";
import App from "./App";
import { wording } from "./lexicon/copy";

// The native window's background follows the theme; it starts as tauri.conf.json's (Netrunner Dark's app surface).
followThemeNative(onThemeApplied, setWindowBackground, windowColour(registry.get(DEFAULT_THEME)!.variants.dark!));

// Last line of defence: an uncaught render error shows its text instead of a blank window.
const fault = (err: unknown) => (
  <div style="height:100%;display:grid;place-items:center;padding:24px;text-align:center;background:var(--surface-app);color:var(--text-danger);font:var(--size-meta-compact) var(--font-fault);letter-spacing:var(--tracking-label);user-select:text">
    {wording.fault(err instanceof Error ? err.message : String(err))}
  </div>
);

render(
  () => (
    <ErrorBoundary fallback={fault}>
      <App />
    </ErrorBoundary>
  ),
  document.getElementById("root")!,
);
