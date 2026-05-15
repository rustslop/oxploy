import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";

// ---------------------------------------------------------------------------
// Mock the DOM globals before importing the module under test.
// The theme module runs side-effects on import (reads localStorage, toggles
// classes, registers a media-query listener), so the mocks must be ready first.
// ---------------------------------------------------------------------------

// localStorage mock with a simple Map backing
const store = new Map<string, string>();
const localStorageMock = {
	getItem: vi.fn((key: string) => store.get(key) ?? null),
	setItem: vi.fn((key: string, value: string) => {
		store.set(key, value);
	}),
	removeItem: vi.fn((key: string) => {
		store.delete(key);
	}),
	clear: vi.fn(() => store.clear()),
	get length() {
		return store.size;
	},
	key: vi.fn((_index: number) => null),
};
vi.stubGlobal("localStorage", localStorageMock);

// document.documentElement.classList.toggle mock
const classListMock = {
	dark: false,
	toggle: vi.fn(function (this: { dark: boolean }, cls: string, force?: boolean) {
		if (cls === "dark") {
			this.dark = force ?? !this.dark;
		}
		return this.dark;
	}),
	contains: vi.fn(function (this: { dark: boolean }, cls: string) {
		return cls === "dark" ? this.dark : false;
	}),
	add: vi.fn(),
	remove: vi.fn(),
};
vi.stubGlobal("document", {
	documentElement: {
		classList: classListMock,
	},
});

// matchMedia mock – we control prefers-color-scheme via a mutable state
let prefersDark = true;
const listeners: Array<() => void> = [];
const matchMediaMock = vi.fn((_query: string) => ({
	matches: prefersDark,
	media: "(prefers-color-scheme: dark)",
	onchange: null,
	addEventListener: vi.fn((_event: string, cb: () => void) => {
		listeners.push(cb);
	}),
	removeEventListener: vi.fn((_event: string, cb: () => void) => {
		const idx = listeners.indexOf(cb);
		if (idx >= 0) listeners.splice(idx, 1);
	}),
	addListener: vi.fn(),
	removeListener: vi.fn(),
	dispatchEvent: vi.fn(),
}));
vi.stubGlobal("window", { matchMedia: matchMediaMock });

// ---------------------------------------------------------------------------
// Helper: simulate an OS-level theme change
// ---------------------------------------------------------------------------
function simulateOsThemeChange(dark: boolean) {
	prefersDark = dark;
	for (const cb of listeners) cb();
}

// ---------------------------------------------------------------------------
// Helper: reload the module so it re-runs its top-level side-effects.
// `initStore` is an optional map of key-value pairs to pre-populate in
// localStorage *before* the module is imported (simulating a stored theme).
// ---------------------------------------------------------------------------
async function importFresh(initStore?: Record<string, string>) {
	vi.resetModules();
	store.clear();
	if (initStore) {
		for (const [k, v] of Object.entries(initStore)) {
			store.set(k, v);
		}
	}
	classListMock.dark = false;
	classListMock.toggle.mockClear();
	listeners.length = 0;
	return import("../../stores/theme.svelte");
}

// ===========================================================================
// Tests
// ===========================================================================
describe("theme store", () => {
	afterEach(() => {
		vi.restoreAllMocks();
	});

	// -----------------------------------------------------------------------
	// Initialization
	// -----------------------------------------------------------------------
	describe("initialization", () => {
		it("defaults to 'system' when localStorage is empty", async () => {
			const { getTheme } = await importFresh();
			expect(getTheme()).toBe("system");
		});

		it("reads stored theme from localStorage", async () => {
			const { getTheme } = await importFresh({ "oxploy-theme": "dark" });
			expect(getTheme()).toBe("dark");
		});

		it("applies 'dark' class when stored theme is dark", async () => {
			await importFresh({ "oxploy-theme": "dark" });
			expect(classListMock.toggle).toHaveBeenCalledWith("dark", true);
		});

		it("does not apply 'dark' class when stored theme is light", async () => {
			await importFresh({ "oxploy-theme": "light" });
			expect(classListMock.toggle).toHaveBeenCalledWith("dark", false);
		});

		it("resolves 'system' to OS preference on init (dark OS)", async () => {
			prefersDark = true;
			await importFresh();
			expect(classListMock.toggle).toHaveBeenCalledWith("dark", true);
		});

		it("resolves 'system' to OS preference on init (light OS)", async () => {
			prefersDark = false;
			await importFresh();
			expect(classListMock.toggle).toHaveBeenCalledWith("dark", false);
		});

		it("registers a media-query listener for OS theme changes", async () => {
			await importFresh();
			expect(matchMediaMock).toHaveBeenCalledWith("(prefers-color-scheme: dark)");
			// The listener is registered inside the if-block
			expect(listeners.length).toBe(1);
		});
	});

	// -----------------------------------------------------------------------
	// setTheme
	// -----------------------------------------------------------------------
	describe("setTheme", () => {
		it("updates the reactive state", async () => {
			const { getTheme, setTheme } = await importFresh();
			expect(getTheme()).toBe("system");

			setTheme("dark");
			expect(getTheme()).toBe("dark");

			setTheme("light");
			expect(getTheme()).toBe("light");
		});

		it("persists the theme to localStorage", async () => {
			const { setTheme } = await importFresh();

			setTheme("dark");
			expect(localStorageMock.setItem).toHaveBeenCalledWith("oxploy-theme", "dark");

			setTheme("light");
			expect(localStorageMock.setItem).toHaveBeenCalledWith("oxploy-theme", "light");

			setTheme("system");
			expect(localStorageMock.setItem).toHaveBeenCalledWith("oxploy-theme", "system");
		});

		it("toggles 'dark' class for 'dark' theme", async () => {
			const { setTheme } = await importFresh();

			setTheme("dark");
			// The last call should be for the explicit "dark" set
			const lastCall = classListMock.toggle.mock.calls[classListMock.toggle.mock.calls.length - 1];
			expect(lastCall).toEqual(["dark", true]);
		});

		it("removes 'dark' class for 'light' theme", async () => {
			const { setTheme } = await importFresh();

			setTheme("light");
			const lastCall = classListMock.toggle.mock.calls[classListMock.toggle.mock.calls.length - 1];
			expect(lastCall).toEqual(["dark", false]);
		});

		it("resolves 'system' to OS preference when setting system mode", async () => {
			prefersDark = true;
			const { setTheme } = await importFresh();

			setTheme("system");
			const lastCall = classListMock.toggle.mock.calls[classListMock.toggle.mock.calls.length - 1];
			expect(lastCall).toEqual(["dark", true]);

			prefersDark = false;
			setTheme("system");
			const newLastCall = classListMock.toggle.mock.calls[classListMock.toggle.mock.calls.length - 1];
			expect(newLastCall).toEqual(["dark", false]);
		});
	});

	// -----------------------------------------------------------------------
	// resolvedTheme
	// -----------------------------------------------------------------------
	describe("resolvedTheme", () => {
		it("returns 'dark' when theme is explicitly dark", async () => {
			const { resolvedTheme } = await importFresh({ "oxploy-theme": "dark" });
			expect(resolvedTheme()).toBe("dark");
		});

		it("returns 'light' when theme is explicitly light", async () => {
			const { resolvedTheme } = await importFresh({ "oxploy-theme": "light" });
			expect(resolvedTheme()).toBe("light");
		});

		it("returns OS preference when theme is 'system' (dark)", async () => {
			prefersDark = true;
			const { resolvedTheme } = await importFresh();
			expect(resolvedTheme()).toBe("dark");
		});

		it("returns OS preference when theme is 'system' (light)", async () => {
			prefersDark = false;
			const { resolvedTheme } = await importFresh();
			expect(resolvedTheme()).toBe("light");
		});
	});

	// -----------------------------------------------------------------------
	// OS-level theme change listener
	// -----------------------------------------------------------------------
	describe("OS theme change listener", () => {
		it("re-applies theme when OS changes and current theme is 'system'", async () => {
			prefersDark = true;
			await importFresh();

			// Initial state: system -> dark (from OS)
			expect(classListMock.toggle).toHaveBeenLastCalledWith("dark", true);

			// Simulate OS switching to light
			simulateOsThemeChange(false);
			expect(classListMock.toggle).toHaveBeenLastCalledWith("dark", false);

			// Simulate OS switching back to dark
			simulateOsThemeChange(true);
			expect(classListMock.toggle).toHaveBeenLastCalledWith("dark", true);
		});

		it("does NOT re-apply theme when OS changes but theme is explicit", async () => {
			await importFresh({ "oxploy-theme": "dark" });

			// Record the number of toggle calls after module init (one call for applying "dark")
			const toggleCallsBefore = classListMock.toggle.mock.calls.length;

			// Simulate OS theme change — should be ignored because theme is "dark", not "system"
			simulateOsThemeChange(false);
			const toggleCallsAfter = classListMock.toggle.mock.calls.length;

			// No additional toggle calls beyond the initial apply
			expect(toggleCallsAfter).toBe(toggleCallsBefore);
		});
	});
});
