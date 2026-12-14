import "./app.css";
import App from "./App.svelte";
import { mount } from "svelte";
import { hashRouteForLinkPath } from "./lib/link-token";

// The pages are chosen by the hash of the address, and the links a person is
// given are paths with a query: `oxploy login` opens `/cli-login?user_code=…`
// (IAM-036), and the panel mails `/accept-invitation?token=…` and
// `/reset-password?token=…` (P17.S25). Each is turned into its hash route
// before the router reads the address, so the link reaches its page.
const linkRoute = hashRouteForLinkPath(window.location.pathname, window.location.search);
if (linkRoute && !window.location.hash) {
	// A navigation, not a replaceState: the router has already read the empty hash by
	// the time this module runs (its imports executed first), and replaceState fires
	// no hashchange, so the sign-in page would stay up and the link would land there.
	window.location.replace(linkRoute);
}

const app = mount(App, { target: document.getElementById("app")! });

export default app;
