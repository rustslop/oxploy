import { describe, expect, it } from "vitest";
import { hashRouteForLinkPath, tokenFromLink } from "../link-token";

describe("hashRouteForLinkPath", () => {
	it("turns a mailed invitation link into its hash route, query kept", () => {
		expect(hashRouteForLinkPath("/accept-invitation", "?token=abc")).toBe("/#/accept-invitation?token=abc");
	});

	it("turns a password-reset link into its hash route", () => {
		expect(hashRouteForLinkPath("/reset-password/", "?token=xyz")).toBe("/#/reset-password?token=xyz");
	});

	it("leaves a path that is no link alone", () => {
		expect(hashRouteForLinkPath("/dashboard", "?token=abc")).toBeNull();
		 expect(hashRouteForLinkPath("/", "")).toBeNull();
	});
});

describe("tokenFromLink", () => {
	it("reads the token from the query of the router", () => {
		expect(tokenFromLink("token=routed", "")).toBe("routed");
	});

	it("keeps the query of the path for a link opened as it is", () => {
		expect(tokenFromLink("", "?token=plain")).toBe("plain");
	});

	it("prefers the routed query and answers empty when neither holds a token", () => {
		expect(tokenFromLink("token=routed", "?token=plain")).toBe("routed");
		expect(tokenFromLink("", "")).toBe("");
	});
});
