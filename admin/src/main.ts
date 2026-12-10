import "./app.css";
import App from "./App.svelte";
import { mount } from "svelte";

// The pages are chosen by the hash of the address, and `oxploy login` opens the browser on
// `/cli-login?user_code=…`, a path with a query (IAM-036). It is turned into the hash route
// before the router reads the address, so the link the CLI prints reaches the page.
if (window.location.pathname.replace(/\/+$/, "") === "/cli-login" && !window.location.hash) {
	window.history.replaceState(null, "", `/#/cli-login${window.location.search}`);
}

const app = mount(App, { target: document.getElementById("app")! });

export default app;
