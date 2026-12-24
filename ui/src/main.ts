import { mount } from "svelte";
import App from "./App.svelte";
import "./app.css";
import { initAppearance } from "./lib/appearance";

initAppearance();

const target = document.getElementById("app");
if (!target) throw new Error("#app missing");

export default mount(App, { target });
