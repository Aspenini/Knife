import "./app.css";
import { mount } from "svelte";
import App from "./App.svelte";

// Desktop feel: no browser context menu outside editable areas, no accidental reloads.
window.addEventListener("contextmenu", (e) => {
  const t = e.target as HTMLElement;
  if (!t.closest("input, textarea, .cm-editor, .xterm, [data-allow-context]")) e.preventDefault();
});
window.addEventListener("keydown", (e) => {
  if ((e.key === "F5" || ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "r")) && !import.meta.env.DEV) e.preventDefault();
});

export default mount(App, { target: document.getElementById("app")! });
