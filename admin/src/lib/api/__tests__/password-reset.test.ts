import { describe, it, expect, vi, beforeEach } from "vitest";

// ---------------------------------------------------------------------------
// Mock fetch globally before importing the module under test.
// ---------------------------------------------------------------------------
const mockFetch = vi.fn();
vi.stubGlobal("fetch", mockFetch);

const { passwordResetApi, authApi } = await import("../client");

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------
function okJson(body: unknown, status = 200) {
	return Promise.resolve(
		new Response(JSON.stringify(body), {
			status,
			headers: { "Content-Type": "application/json" },
		}),
	);
}

function errResponse(status: number, detail: string) {
	return Promise.resolve(
		new Response(JSON.stringify({ detail }), {
			status,
			headers: { "Content-Type": "application/json" },
		}),
	);
}

beforeEach(() => {
	mockFetch.mockReset();
});

// ===========================================================================
// passwordResetApi.request
// ===========================================================================
describe("passwordResetApi.request", () => {
	it("sends POST to /api/v1/auth/forgot-password with email", async () => {
		mockFetch.mockReturnValue(okJson({ ok: true }));

		const result = await passwordResetApi.request("user@example.com");

		expect(mockFetch).toHaveBeenCalledTimes(1);
		const [url, init] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/auth/forgot-password");
		expect(init.method).toBe("POST");
		expect(JSON.parse(init.body)).toEqual({ email: "user@example.com" });
		expect(init.credentials).toBe("include");
		expect(init.headers["Content-Type"]).toBe("application/json");
		expect(result).toEqual({ ok: true });
	});

	it("throws on non-2xx response", async () => {
		mockFetch.mockReturnValue(errResponse(422, "Invalid email format"));

		await expect(passwordResetApi.request("bad")).rejects.toThrow("Invalid email format");
	});

	it("throws with statusText when body has no detail", async () => {
		mockFetch.mockReturnValue(
			Promise.resolve(
				new Response(JSON.stringify({}), {
					status: 500,
					statusText: "Internal Server Error",
					headers: { "Content-Type": "application/json" },
				}),
			),
		);

		await expect(passwordResetApi.request("user@example.com")).rejects.toThrow("Internal Server Error");
	});
});

// ===========================================================================
// passwordResetApi.reset
// ===========================================================================
describe("passwordResetApi.reset", () => {
	it("sends POST to /api/v1/auth/reset-password with token and password", async () => {
		mockFetch.mockReturnValue(okJson({ ok: true }));

		const result = await passwordResetApi.reset("reset-token-abc", "newSecurePw123!");

		expect(mockFetch).toHaveBeenCalledTimes(1);
		const [url, init] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/auth/reset-password");
		expect(init.method).toBe("POST");
		expect(JSON.parse(init.body)).toEqual({
			token: "reset-token-abc",
			password: "newSecurePw123!",
		});
		expect(result).toEqual({ ok: true });
	});

	it("throws on expired token error", async () => {
		mockFetch.mockReturnValue(errResponse(410, "Token expired"));

		await expect(passwordResetApi.reset("expired", "pw")).rejects.toThrow("Token expired");
	});
});

// ===========================================================================
// authApi.enroll2FA (2FA enrollment)
// ===========================================================================
describe("authApi.enroll2FA", () => {
	it("sends POST to /api/v1/auth/2fa/enroll with password and returns secret + codes", async () => {
		const resp = {
			secret: "JBSWY3DPEHPK3PXP",
			qr_svg_b64: "data:image/svg+xml;base64,PHN2Zy8+",
			recovery_codes: ["abcd-efgh", "ijkl-mnop"],
		};
		mockFetch.mockReturnValue(okJson(resp));

		const result = await authApi.enroll2FA({ password: "currentPw" });

		expect(mockFetch).toHaveBeenCalledTimes(1);
		const [url, init] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/auth/2fa/enroll");
		expect(init.method).toBe("POST");
		expect(JSON.parse(init.body)).toEqual({ password: "currentPw" });
		expect(result).toEqual(resp);
		expect(result.secret).toBe("JBSWY3DPEHPK3PXP");
		expect(result.recovery_codes).toHaveLength(2);
	});

	it("throws on incorrect password", async () => {
		mockFetch.mockReturnValue(errResponse(401, "Invalid password"));

		await expect(authApi.enroll2FA({ password: "wrong" })).rejects.toThrow("Invalid password");
	});
});

// ===========================================================================
// authApi.verify2FA (2FA verification)
// ===========================================================================
describe("authApi.verify2FA", () => {
	it("sends POST to /api/v1/auth/2fa/verify with code and returns enabled status", async () => {
		mockFetch.mockReturnValue(okJson({ enabled: true }));

		const result = await authApi.verify2FA({ code: "123456" });

		expect(mockFetch).toHaveBeenCalledTimes(1);
		const [url, init] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/auth/2fa/verify");
		expect(init.method).toBe("POST");
		expect(JSON.parse(init.body)).toEqual({ code: "123456" });
		expect(result).toEqual({ enabled: true });
	});

	it("throws on invalid code", async () => {
		mockFetch.mockReturnValue(errResponse(400, "Invalid TOTP code"));

		await expect(authApi.verify2FA({ code: "000000" })).rejects.toThrow("Invalid TOTP code");
	});
});

// ===========================================================================
// authApi.disable2FA (2FA disable)
// ===========================================================================
describe("authApi.disable2FA", () => {
	it("sends POST to /api/v1/auth/2fa/disable with password and returns disabled status", async () => {
		mockFetch.mockReturnValue(okJson({ disabled: true }));

		const result = await authApi.disable2FA({ password: "currentPw" });

		expect(mockFetch).toHaveBeenCalledTimes(1);
		const [url, init] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/auth/2fa/disable");
		expect(init.method).toBe("POST");
		expect(JSON.parse(init.body)).toEqual({ password: "currentPw" });
		expect(result).toEqual({ disabled: true });
	});

	it("throws when 2FA is not enabled", async () => {
		mockFetch.mockReturnValue(errResponse(400, "2FA is not enabled"));

		await expect(authApi.disable2FA({ password: "pw" })).rejects.toThrow("2FA is not enabled");
	});
});

// ===========================================================================
// authApi.generateBackupCodes (2FA backup codes)
// ===========================================================================
describe("authApi.generateBackupCodes", () => {
	it("sends POST to /api/v1/auth/2fa/backup-codes with password and returns new codes", async () => {
		const resp = {
			recovery_codes: ["new-code-1", "new-code-2", "new-code-3"],
		};
		mockFetch.mockReturnValue(okJson(resp));

		const result = await authApi.generateBackupCodes({ password: "currentPw" });

		expect(mockFetch).toHaveBeenCalledTimes(1);
		const [url, init] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/auth/2fa/backup-codes");
		expect(init.method).toBe("POST");
		expect(JSON.parse(init.body)).toEqual({ password: "currentPw" });
		expect(result).toEqual(resp);
		expect(result.recovery_codes).toHaveLength(3);
	});

	it("throws on incorrect password", async () => {
		mockFetch.mockReturnValue(errResponse(401, "Invalid password"));

		await expect(authApi.generateBackupCodes({ password: "wrong" })).rejects.toThrow("Invalid password");
	});
});
