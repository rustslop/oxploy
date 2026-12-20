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
	/** The stack's data directory on this machine, where the proxies write their logs. */
	dataDir: process.env.OXPLOY_E2E_DATA_DIR || undefined,
	/** Where the stack's proxy answers, when its Docker host published the web port. A spec that sends a request through the proxy (requests.spec.ts) needs it; the rest do not. */
	proxy: process.env.OXPLOY_E2E_PROXY || undefined,
	/** Where the stack's proxy answers TLS, for the Caddy custom-certificate spec (proxy.spec.ts). */
	proxySecure: process.env.OXPLOY_E2E_PROXY_SECURE || undefined,
	/** Where the stack's S3 stand-in answers, when its Docker host published the port. A spec that makes a backup destination (databases.spec.ts) needs it. */
	s3: process.env.OXPLOY_E2E_S3 || undefined,
	/** Where the stack's Telegram stand-in answers, when the ready line carried it. A spec that proves a message lands in the thread of its event (notifications.spec.ts) needs it. */
	telegram: process.env.OXPLOY_E2E_TELEGRAM || undefined,
	/** Where the fake GitHub of the stack answers, when the ready line carried it. A spec that makes a preview of its pull request (preview.spec.ts) needs it. */
	github: process.env.OXPLOY_E2E_GITHUB || undefined,
	/** Where the stack points the panel for the Cloudflare API of a DNS provider, when the ready line carried it. A spec that makes a provider and its records against it (dns.spec.ts) needs it. */
	dns: process.env.OXPLOY_E2E_DNS || undefined,
	/** The issuer an SSO provider names so the auth service inside the stack reaches the OpenID Connect stand-in, when the ready line carried it. A spec that deploys forward auth (dns.spec.ts) needs it. */
	oidc: process.env.OXPLOY_E2E_OIDC || undefined,
};

/** Open a page of the admin SPA by its route, such as `dashboard/projects`. */
export function open(page: Page, route: string) {
	return page.goto(`${stack.url}/#/${route}`);
}
