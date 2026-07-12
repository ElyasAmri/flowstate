import { mount } from "svelte";
import App from "./App.svelte";
import { setLang } from "../lib/i18n.svelte";

// The inbox defaults to English; staff can switch to Arabic in the header.
setLang("en");
mount(App, { target: document.getElementById("app")! });
