export type Theme = "light" | "dark" | "system";

const STORAGE_KEY = "oxploy-theme";

function getSystemTheme(): "light" | "dark" {
	if (typeof window === "undefined") return "dark";
	return window.matchMedia("(prefers-color-scheme: dark)").matches
		? "dark"
		: "light";
}

function readStoredTheme(): Theme {
	if (typeof localStorage === "undefined") return "system";
	return (localStorage.getItem(STORAGE_KEY) as Theme) ?? "system";
}

function applyTheme(t: Theme) {
	const resolved = t === "system" ? getSystemTheme() : t;
	document.documentElement.classList.toggle("dark", resolved === "dark");
}

// Initialize on import
const stored = readStoredTheme();
applyTheme(stored);

// Reactive state -- must be declared before the listener that reads it
let theme = $state<Theme>(stored);

// Listen for OS-level theme changes when in "system" mode
if (typeof window !== "undefined") {
	const mq = window.matchMedia("(prefers-color-scheme: dark)");
	mq.addEventListener("change", () => {
		if (theme === "system") {
			applyTheme("system");
		}
	});
}

export function getTheme(): Theme {
	return theme;
}

export function setTheme(value: Theme) {
	theme = value;
	if (typeof localStorage !== "undefined") {
		localStorage.setItem(STORAGE_KEY, value);
	}
	applyTheme(value);
}

export function resolvedTheme(): "light" | "dark" {
	return theme === "system" ? getSystemTheme() : theme;
}
