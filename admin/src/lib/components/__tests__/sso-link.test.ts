import { beforeEach, describe, expect, it, vi } from "vitest";
import { mount, unmount } from "svelte";

const mockFetch = vi.fn();
vi.stubGlobal("fetch", mockFetch);

const { default: SsoLink } = await import("../shared/SsoLink.svelte");

const okJson = (body: unknown) =>
	Promise.resolve(new Response(JSON.stringify(body), { status: 200, headers: { "Content-Type": "application/json" } }));

async function flush(rounds = 8) {
	for (let i = 0; i < rounds; i++) await new Promise((r) => setTimeout(r, 0));
}

describe("linking an SSO identity", () => {
	beforeEach(() => {
		mockFetch.mockReset();
	});

	it("starts a link flow and sends the new tab to the provider", async () => {
		const tab = { location: { href: "" }, close: vi.fn() };
		const open = vi.spyOn(window, "open").mockReturnValue(tab as unknown as Window);
		mockFetch.mockImplementation((url: string) =>
			url.endsWith("/sso/providers")
				? okJson([{ provider_id: "acme", domain: "acme.test" }])
				: okJson({ protocol: "oidc", redirect_url: "https://idp.acme.test/authorize?state=s" }),
		);
		const target = document.createElement("div");
		document.body.appendChild(target);
		const app = mount(SsoLink, { target });
		await flush();

		expect(target.textContent).toContain("not linked");
		[...target.querySelectorAll("button")].find((b) => b.textContent?.includes("Link my account"))!.click();
		await flush();

		expect(mockFetch.mock.calls.map(([url]) => String(url)).some((u) => u.endsWith("/sso/acme/login?link=true"))).toBe(true);
		expect(tab.location.href).toBe("https://idp.acme.test/authorize?state=s");
		expect(target.textContent).toContain("new tab");

		open.mockRestore();
		await unmount(app);
		target.remove();
	});

	it("shows nothing when there is no provider", async () => {
		mockFetch.mockImplementation(() => okJson([]));
		const target = document.createElement("div");
		document.body.appendChild(target);
		const app = mount(SsoLink, { target });
		await flush();
		expect(target.textContent?.trim()).toBe("");
		await unmount(app);
		target.remove();
	});
});
