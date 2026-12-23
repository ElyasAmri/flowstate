import { invoke, isTauri } from "@tauri-apps/api/core";
import { mount, tick } from "svelte";
import App from "./App.svelte";
import "./app.css";

const app = mount(App, {
  target: document.getElementById("app")!,
});

if (isTauri()) {
  void tick().then(() => invoke("shell_ready"));
}

export default app;
