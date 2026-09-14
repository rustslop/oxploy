// @vitest-environment jsdom
import { describe, it, expect, vi, beforeEach } from "vitest";
import { mount, unmount } from "svelte";

// F4 ui-fixes round: J-27 (registry default URL + failure toast),
// J-53 (real 404 page for the `*` fallback). fetch is stubbed before
// importing pages (their useQuery calls fire from onMount).
const mockFetch = vi.fn();
vi.stubGlobal("fetch", mockFetch);

const NotFound = (await import("../NotFound.svelte")).default;
const Registry = (await import("../settings/Registry.svelte")).default;
const { defaultRegistryUrl } = await import("../settings/Registry.svelte");

function okJson(body: unknown) {
	return Promise.resolve(
		new Response(JSON.stringify(body), {
			status: 200,
			headers: { "Content-Type": "application/json" },
		}),
	);
}

function emptyList() {
	return okJson({ data: [], page: 1, per_page: 20, total: 0, total_pages: 1 });
}

async function flushAsync(rounds = 4) {
	for (let i = 0; i < rounds; i++) {
		await new Promise((r) => setTimeout(r, 0));
	}
}

beforeEach(() => {
	mockFetch.mockReset();
	mockFetch.mockImplementation(() => emptyList());
	document.title = "";
});

describe("NotFound page (J-53)", () => {
	it("renders a real 404 page with a link back to the dashboard", async () => {
		const target = document.createElement("div");
		document.body.appendChild(target);
		const app = mount(NotFound, { target });

		const text = document.body.textContent ?? "";
		expect(text).toContain("404");
		expect(text).toContain("does not exist or has been moved");
		expect(text).toContain("Back to Dashboard");

		const button = target.querySelector("button");
		expect(button?.textContent).toContain("Back to Dashboard");
		// Must NOT be the old Login-page fallback.
		expect(text).not.toContain("Sign in");

		await unmount(app);
		target.remove();
	});

	it("sets the tab title", () => {
		const target = document.createElement("div");
		document.body.appendChild(target);
		const app = mount(NotFound, { target });

		expect(document.title).toBe("Page Not Found — Oxploy");

		unmount(app);
		target.remove();
	});
});

describe("Registry default URL per provider type (J-27)", () => {
	it("defaults dockerhub to the upstream Docker Hub API endpoint", () => {
		expect(defaultRegistryUrl("dockerhub")).toBe("https://index.docker.io/v1/");
	});

	it("defaults gcr and ghcr to their registry roots", () => {
		expect(defaultRegistryUrl("gcr")).toBe("https://gcr.io");
		expect(defaultRegistryUrl("ghcr")).toBe("https://ghcr.io");
	});

	it("leaves ecr and custom empty so the form collects the real URL", () => {
		expect(defaultRegistryUrl("ecr")).toBe("");
		expect(defaultRegistryUrl("custom")).toBe("");
	});
});

describe("Registry page render (J-27)", () => {
	it("renders the header and empty state", async () => {
		const target = document.createElement("div");
		document.body.appendChild(target);
		const app = mount(Registry, { target });

		expect(document.body.textContent).toContain("Registry");
		await flushAsync();
		expect(document.body.textContent).toContain("No registries configured");

		await unmount(app);
		target.remove();
	});

	it("renders a registry row from the BE response shape", async () => {
		mockFetch.mockImplementation(() =>
			okJson({
				data: [
					{
						id: "reg1",
						registry_name: "hub",
						registry_url: "https://index.docker.io/v1/",
						registry_type: "dockerhub",
						image_prefix: "myorg",
						username: "user",
						organization_id: "default",
						created_at: "2026-01-01T00:00:00Z",
					},
				],
				page: 1,
				per_page: 20,
				total: 1,
				total_pages: 1,
			}),
		);
		const target = document.createElement("div");
		document.body.appendChild(target);
		const app = mount(Registry, { target });
		await flushAsync();

		const text = document.body.textContent ?? "";
		expect(text).toContain("hub");
		expect(text).toContain("https://index.docker.io/v1/");
		expect(text).toContain("dockerhub");
		expect(text).toContain("myorg");

		await unmount(app);
		target.remove();
	});
});
