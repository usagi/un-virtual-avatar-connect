import { mount } from "svelte";
import "./app.css";
import "./styles/un-series.css";
import {panel,startController} from "./lib/gamePrep/controller.svelte"
import Quick from "./lib/gamePrep/Quick.svelte"
import "./vendor/unuit/theme-preview.css";
import "./vendor/unuit/theme-bridge.css";
import "./vendor/unuit/theme-list.css";
import "./daily.css";
import App from "./App.svelte";
import { eventsStore } from "./lib/events.svelte";
import { runtimeSnapshotStore } from "./lib/runtimeSnapshot.svelte";

document.documentElement.dataset.unProduct = "vac";
document.documentElement.dataset.unDesign ??= "hybrid";

// Control API の WebSocket を起動時に 1 本張る。
// 以降、各コンポーネントは eventsStore.recent / eventsStore.connection を参照するだけで良い。
// 失敗しても自動再接続が走るので、VAC 未起動でも GUI 自体は動く。
// Design fixtures do not run a VAC event stream. Never simulate a live connection.
if (import.meta.env.VITE_UN_DESIGN_PREVIEW !== "1") {
    startController();
    if (!panel) eventsStore.connect();
}
if (!panel) runtimeSnapshotStore.start();

const app = mount(panel ? Quick : App, {
	target: document.getElementById("app")!,
});

export default app;
