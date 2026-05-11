const API_BASE = "/api/v1";

export async function apiFetch<T>(
	path: string,
	options?: RequestInit,
): Promise<T> {
	const res = await fetch(`${API_BASE}${path}`, {
		credentials: "include",
		headers: { "Content-Type": "application/json" },
		...options,
	});
	if (!res.ok) {
		const body = await res.json().catch(() => ({}));
		throw new Error(body.detail || res.statusText);
	}
	return res.json();
}

export interface LoginRequest {
	email: string;
	password: string;
}

export interface LoginResponse {
	/** Set to true when the server requires 2FA before completing login. */
	twoFactorRedirect?: boolean;
}

export interface Challenge2FARequest {
	code: string;
}

export interface Challenge2FABackupRequest {
	code: string;
}

export interface RegisterRequest {
	name: string;
	lastName: string;
	email: string;
	password: string;
	confirmPassword: string;
}

export const authApi = {
	login: (body: LoginRequest) =>
		apiFetch<LoginResponse>("/auth/login", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	challenge2FA: (body: Challenge2FARequest) =>
		apiFetch<void>("/auth/challenge-2fa", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	challenge2FABackup: (body: Challenge2FABackupRequest) =>
		apiFetch<void>("/auth/challenge-2fa/backup", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	register: (body: RegisterRequest) =>
		apiFetch<void>("/auth/register", {
			method: "POST",
			body: JSON.stringify(body),
		}),
};
