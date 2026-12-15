import type { Page } from "@playwright/test";

/** One setting of the E2E stack, which Playwright kept in the environment when the stack said it was ready. */
function need(name: string): string {
	const value = process.env[name];
	if (!value) {
		throw new Error(
			`no E2E stack: ${name} is not set. The specs run through \`bunx playwright test\`, which starts one for them (playwright.config.ts).`,
		);
	}
	return value;
}

/** The E2E stack the suite runs against (P01.S05): one clean environment, with its admin and a project in it. */
export const stack = {
	/** Where the server answers this machine: its admin SPA and its API. */
	url: need("OXPLOY_E2E_URL"),
	email: need("OXPLOY_E2E_EMAIL"),
	password: need("OXPLOY_E2E_PASSWORD"),
	/** The project the stack made, and what it holds. */
	project: need("OXPLOY_E2E_PROJECT"),
	application: need("OXPLOY_E2E_APPLICATION"),
	compose: need("OXPLOY_E2E_COMPOSE"),
	database: need("OXPLOY_E2E_DATABASE"),
	/** Where the stack's proxy answers, when its Docker host published the web port. A spec that sends a request through the proxy (requests.spec.ts) needs it; the rest do not. */
	proxy: process.env.OXPLOY_E2E_PROXY || undefined,
	/** Where the stack's S3 stand-in answers, when its Docker host published the port. A spec that makes a backup destination (databases.spec.ts) needs it. */
	s3: process.env.OXPLOY_E2E_S3 || undefined,
	/** Where the stack's Telegram stand-in answers, when the ready line carried it. A spec that proves a message lands in the thread of its event (notifications.spec.ts) needs it. */
	telegram: process.env.OXPLOY_E2E_TELEGRAM || undefined,
};

/** Open a page of the admin SPA by its route, such as `dashboard/projects`. */
export function open(page: Page, route: string) {
	return page.goto(`${stack.url}/#/${route}`);
}
