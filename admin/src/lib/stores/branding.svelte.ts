import { whitelabelApi, type Whitelabel } from "$lib/api/client";

/** What is uploaded in each slot, and the largest upload the panel takes for it. */
export const BRANDING_SLOTS = [
	{ slot: "logo", label: "Logo", limit: "2 MiB", help: "Shown in the sidebar and on the sign-in pages." },
	{ slot: "favicon", label: "Favicon", limit: "512 KiB", help: "Shown in the tab of the browser." },
] as const;

export type BrandingSlot = (typeof BRANDING_SLOTS)[number]["slot"];

/** The colors the panel answers for an instance nobody has branded (`WhitelabelSettings::default`, `routers/whitelabel.rs`). */
export const DEFAULT_BRAND_COLORS = {
	primary_color: "#6366f1",
	secondary_color: "#0f172a",
	accent_color: "#06b6d4",
};

class Branding {
	settings = $state<Whitelabel | null>(null);
	/** Changes with every read, so an image the browser may keep for a minute is asked for again. */
	read = $state(0);

	get name(): string {
		return this.settings?.app_name || "Oxploy";
	}

	/** The uploaded logo, or `null` where the panel's own mark is shown. */
	get logo(): string | null {
		const url = this.settings?.logo_url;
		return url ? `${url}?v=${this.read}` : null;
	}

	/** The colors, once an administrator has saved the branding; before that the panel keeps its own look. */
	get colors(): Whitelabel | null {
		return this.settings?.configured ? this.settings : null;
	}

	/** Reads the branding where anyone can read it, and applies what the document shows: the icon of the tab. */
	async load(): Promise<void> {
		try {
			this.settings = await whitelabelApi.public();
		} catch {
			return;
		}
		this.read += 1;
		if (typeof document === "undefined") return;
		const icon = document.head.querySelector<HTMLLinkElement>('link[rel="icon"]');
		if (!icon) return;
		const url = this.settings.favicon_url;
		if (url) {
			// The panel sends the type it detected at the upload; the browser reads it from the bytes.
			icon.removeAttribute("type");
			icon.href = `${url}?v=${this.read}`;
		} else {
			icon.type = "image/svg+xml";
			icon.href = "/favicon.svg";
		}
	}
}

/** The branding of the instance, read when the panel's pages open and again after it is saved. */
export const branding = new Branding();
