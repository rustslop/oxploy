import { afterEach, describe, expect, it, vi } from "vitest";
import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import config from "../playwright.config";

// What P01.S15 measured the need for (docs/plans/01-test-harness.md, TST-022): a sign-in
// verifies the password with Argon2, which took 6.7 to 6.9 s a request on the Docker test bed.
const SIGN_IN_MAY_TAKE = 30_000;
const PLAYWRIGHT_TEST_TIMEOUT = 30_000;
const PLAYWRIGHT_EXPECT_TIMEOUT = 5_000;

const runner = vi.hoisted(() => {
	type Run = (fixtures: { page: unknown }) => Promise<void>;
	type DashboardWait = { url: RegExp; wait: number | undefined; timeoutInForce: number | undefined };
	const waits: DashboardWait[] = [];
	const tests: { title: string; run: Run }[] = [];
	const timeoutSetSoFar: { ms: number | undefined } = { ms: undefined };
	const element = {
		fill: async () => {},
		click: async () => {},
		toBeVisible: async () => {},
		getAttribute: async () => "true",
		isVisible: async () => false,
		first: () => element,
	};
	const page = {
		goto: async () => null,
		getByLabel: () => element,
		getByRole: () => element,
		getByText: () => element,
		on: () => {},
		waitForTimeout: async () => {},
		context: () => ({
			storageState: async () => {},
			clearCookies: async () => {},
			newCDPSession: async () => ({ send: async () => ({ authenticatorId: "mock" }) }),
		}),
	};
	const dashboard = {
		toHaveURL: (url: RegExp, options?: { timeout?: number }) => {
			waits.push({ url, wait: options?.timeout, timeoutInForce: timeoutSetSoFar.ms });
		},
	};
	return {
		waits,
		tests,
		page,
		timeoutSetSoFar,
		test: Object.assign(
			(title: string, run: Run) => {
				tests.push({ title, run });
			},
			{
				use: () => {},
				setTimeout: (ms: number) => {
					timeoutSetSoFar.ms = ms;
				},
			},
		),
		expect: (actual: unknown) => (actual === page ? dashboard : element),
	};
});

vi.mock("@playwright/test", () => ({
	test: runner.test,
	expect: runner.expect,
	defineConfig: (given: unknown) => given,
}));

const E2E = resolve(process.cwd(), "e2e");
const specModule = import.meta.glob("../e2e/*.ts");

const STACK = {
	OXPLOY_E2E_URL: "http://127.0.0.1:3000",
	OXPLOY_E2E_EMAIL: "admin@example.com",
	OXPLOY_E2E_PASSWORD: "made-up-for-this-test",
	OXPLOY_E2E_PROJECT: "browser",
	OXPLOY_E2E_APPLICATION: "browser-app",
	OXPLOY_E2E_COMPOSE: "browser-compose",
	OXPLOY_E2E_DATABASE: "browser-db",
};

function specsThatTypeThePassword(): string[] {
	return readdirSync(E2E)
		.filter((name) => name.endsWith(".ts"))
		.filter((name) => readFileSync(resolve(E2E, name), "utf8").includes("stack.password"))
		.sort();
}

async function runTheTestOf(file: string): Promise<void> {
	for (const [group, value] of Object.entries(STACK)) {
		vi.stubEnv(group, value);
	}
	vi.resetModules();
	runner.tests.length = 0;
	runner.waits.length = 0;
	runner.timeoutSetSoFar.ms = undefined;
	await specModule[`../e2e/${file}`]!();
	// A file may carry more tests than its sign-in (auth.spec.ts gained the link tests of
	// P17.S25): the sign-in is the one named for signing in, and setup.ts has only it.
	// (identity.spec.ts is not run through here: it has no sign-in test of its own.)
	const signIn = runner.tests.find((entry) => entry.title.includes("sign"));
	expect(signIn, `${file} registers its sign-in test`).toBeTruthy();
	await signIn!.run({ page: runner.page });
}

describe("a spec that types the stack's password", () => {
	afterEach(() => {
		vi.unstubAllEnvs();
	});

	it("is one of the specs that sign the admin in, plus the step-up spec, and no other", () => {
		// passkeys.spec.ts also signs in with the stack password (P14.S08);
		// identity.spec.ts covers the step-up prompt.
		expect(specsThatTypeThePassword()).toEqual([
			"auth.spec.ts",
			"identity.spec.ts",
			"passkeys.spec.ts",
			"setup.ts",
		]);
	});

	it("identity.spec.ts types the password only into the step-up prompt", () => {
		const source = readFileSync(resolve(E2E, "identity.spec.ts"), "utf8");
		expect(source.match(/stack\.password/g)).toHaveLength(1);
		expect(source.indexOf('page.getByLabel("Password").fill(stack.password)')).toBeGreaterThan(
			source.indexOf("Confirm it is you"),
		);
	});

	// Only the sign-in specs wait for the dashboard: identity.spec.ts types the password
	// into the step-up prompt and arrives already signed in (setup.ts storage state).
	describe.each(["auth.spec.ts", "setup.ts"])("%s", (file) => {
		it("waits 30 s for the dashboard, whole, besides the time any test gets for its page", async () => {
			await runTheTestOf(file);
			expect(runner.waits).toHaveLength(file === "passkeys.spec.ts" ? 2 : 1);
			for (const { url, wait, timeoutInForce } of runner.waits) {
				expect(url).toEqual(/\/dashboard$/);
				const waitFor = wait ?? config.expect?.timeout ?? PLAYWRIGHT_EXPECT_TIMEOUT;
				const testHas = timeoutInForce ?? config.timeout ?? PLAYWRIGHT_TEST_TIMEOUT;
				const pageMayTake = testHas - waitFor;
				expect(
					pageMayTake,
					`${file} waits ${waitFor} ms for the dashboard out of the ${testHas} ms its test has`,
				).toBeGreaterThanOrEqual(config.timeout ?? PLAYWRIGHT_TEST_TIMEOUT);
				expect(waitFor).toBeGreaterThanOrEqual(SIGN_IN_MAY_TAKE);
			}
		});
	});
});
