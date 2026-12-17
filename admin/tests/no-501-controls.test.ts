import { describe, expect, it } from "vitest";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";

// P17.S02 (UI-004, UI-021): no visible control leads to a 501. The routes that
// answer 501 unconditionally are named here; none may be called by the admin's
// source. Conditional 501 controls are shown as unavailable (Telemetry's AWS
// CloudWatch test is disabled, proven in monitoring.spec.ts).
const ALWAYS_501: readonly { name: string; pattern: RegExp }[] = [
	{ name: "billing", pattern: /\/billing\b/ },
	{ name: "license activation", pattern: /\/license\/activate\b/ },
	{ name: "GPU setup", pattern: /\/settings\/gpu\/setup\b/ },
	{ name: "GitHub token refresh", pattern: /\/github\/refresh-token\b/ },
	{ name: "Bitbucket access token", pattern: /\/bitbucket\/access-token\b/ },
	{ name: "Bitbucket refresh token", pattern: /\/bitbucket\/refresh-token\b/ },
];

function sources(dir: string, out: string[] = []): string[] {
	for (const entry of readdirSync(dir, { withFileTypes: true })) {
		const path = join(dir, entry.name);
		if (entry.isDirectory()) {
			if (entry.name !== "__tests__") sources(path, out);
		} else if (
			(entry.name.endsWith(".ts") || entry.name.endsWith(".svelte")) &&
			entry.name !== "generated.ts"
		) {
			out.push(path);
		}
	}
	return out;
}

describe("no visible control calls a route that always answers 501", () => {
	it("names no always-501 route in the admin source", () => {
		const problems: string[] = [];
		for (const file of sources(join(process.cwd(), "src"))) {
			const text = readFileSync(file, "utf8");
			for (const route of ALWAYS_501) {
				if (route.pattern.test(text)) problems.push(`${file}: ${route.name}`);
			}
		}
		expect(problems).toEqual([]);
	});
});
