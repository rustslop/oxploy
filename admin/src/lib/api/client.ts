import type { Schema } from "./generated";
import {
	STEP_UP_HEADER,
	askStepUp,
	forgetStepUpGrant,
	liveStepUpGrant,
	type StepUpGrant,
} from "./step-up.svelte";

// A type the OpenAPI document has a schema for is that schema, read from `generated.ts`. One whose answer the
// document types only as an object is declared here by hand, with only fields the API sends (UI-028).

const API_BASE = "/api/v1";

interface PaginatedData<T> {
	data: T[];
	page: number;
	per_page: number;
	total: number;
	total_pages: number;
}

/**
 * An answer the API refused, as RFC 9457 problem details (routers answer through `ApiError`,
 * which sets `application/problem+json`). The message is the problem's `detail`; `fields` is
 * its member `errors`, which a 422 fills with each refused field and the reasons it was refused.
 */
export class ApiError extends Error {
	constructor(
		message: string,
		readonly status: number,
		readonly fields: Record<string, string[]> = {},
	) {
		super(message);
		this.name = "ApiError";
	}
}

/** The `errors` member of a problem, keeping a field only when its reasons are a list of text. */
function problemFields(value: unknown): Record<string, string[]> {
	if (!value || typeof value !== "object") return {};
	const fields: Record<string, string[]> = {};
	for (const [name, reasons] of Object.entries(value)) {
		if (!Array.isArray(reasons)) continue;
		const kept = reasons.filter((reason): reason is string => typeof reason === "string");
		if (kept.length > 0) fields[name] = kept;
	}
	return fields;
}

/** Whether a `403` is the API holding the request for the confirmation of a destructive action. */
async function heldForStepUp(res: Response): Promise<boolean> {
	const body: unknown = await res.clone().json().catch(() => null);
	return typeof (body as { detail?: unknown } | null)?.detail === "string"
		&& (body as { detail: string }).detail.startsWith("step-up confirmation required");
}

/**
 * One request to the API. Where the instance asks that a destructive action be confirmed again
 * (IAM-035), the last grant goes with it, and a request the API holds for that confirmation waits
 * for the dialog (`StepUpPrompt.svelte`) and is sent again with the grant the dialog obtained.
 */
async function request(path: string, options?: RequestInit): Promise<Response> {
	const send = (grant: string | null) => {
		const base: Record<string, string> = (options?.headers as Record<string, string> | undefined)
			?? { "Content-Type": "application/json" };
		return fetch(`${API_BASE}${path}`, {
			credentials: "include",
			...options,
			headers: grant ? { ...base, [STEP_UP_HEADER]: grant } : base,
		});
	};
	const res = await send(liveStepUpGrant());
	if (res.status !== 403 || !(await heldForStepUp(res))) return res;
	forgetStepUpGrant();
	return send(await askStepUp());
}

/** The `ApiError` of a refused answer: its problem `detail`, or its status line, and the fields it refused. */
async function problemError(res: Response): Promise<ApiError> {
	const body: unknown = await res.json().catch(() => ({}));
	const problem = body && typeof body === "object" ? (body as Record<string, unknown>) : {};
	const detail = typeof problem.detail === "string" ? problem.detail : "";
	return new ApiError(
		detail || `${res.status} ${res.statusText}`.trim(),
		res.status,
		problemFields(problem.errors),
	);
}

export async function apiFetch<T>(
	path: string,
	options?: RequestInit,
): Promise<T> {
	const res = await request(path, options);
	// The server's SPA root-fallback answers unmatched /api routes with
	// HTTP 200 + text/html. Treat that as an error instead of letting
	// res.json() blow up (or worse, mask the failure as success).
	if (res.ok && (res.headers.get("content-type") || "").includes("text/html")) {
		throw new Error(`API route not found — html fallback (${path})`);
	}
	// A 204 answers no body; a caller reading `void` gets it.
	if (res.status === 204) return undefined as T;
	if (!res.ok) throw await problemError(res);
	return res.json();
}

/** Canonical app_name derivation (mirrors dokploy cleanAppName in
 * packages/server/src/db/schema/utils.ts): trim, spaces -> hyphens,
 * lowercase. Module-internal only (J-48: the export was dead — no external
 * call sites; the BE now enforces name sanitization itself, J-22). */
function cleanAppName(name: string): string {
	return name.trim().replace(/ /g, "-").toLowerCase();
}

async function apiFetchList<T>(path: string): Promise<T[]> {
	const res = await apiFetch<PaginatedData<T> | T[]>(path);
	if (Array.isArray(res)) return res;
	return res.data;
}

/**
 * A request whose body the caller reads itself, as the upload does (by its status) and the
 * deployment logs do (as text): on a 2xx answer the raw `Response` is returned unread. A
 * refused answer is thrown as an `ApiError`, as `apiFetch` throws it, so a change the API
 * refuses is never taken for a success by `useMutation` or a caller's `try` block.
 */
export async function apiFetchRaw(
	path: string,
	options?: RequestInit,
): Promise<Response> {
	const res = await request(path, options);
	if (res.ok && (res.headers.get("content-type") || "").includes("text/html")) {
		throw new Error(`API route not found — html fallback (${path})`);
	}
	if (!res.ok) throw await problemError(res);
	return res;
}

// ── Auth ──────────────────────────────────────────────────────────────

export type LoginRequest = Schema<"LoginRequest">;

export type LoginResponse = Schema<"LoginResponse">;

export type Challenge2FARequest = Schema<"Challenge2faRequest">;

export const authApi = {
	login: (body: LoginRequest) =>
		apiFetch<LoginResponse>("/auth/login", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	register: (body: {
		email: string;
		password: string;
		first_name?: string;
		last_name?: string;
		setup_token?: string;
	}) =>
		apiFetch<{ mfa_required: boolean }>("/auth/register", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	// J-7: the backend has a single challenge route (POST /auth/2fa/challenge,
	// routers/auth.rs challenge_2fa) that accepts EITHER a TOTP code or a
	// recovery/backup code in `code`. There is no /auth/2fa/challenge/backup
	// route — recovery codes must go through this same endpoint.
	challenge2FA: (body: Challenge2FARequest & { email: string }) =>
		apiFetch<void>("/auth/2fa/challenge", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	logout: () => {
		forgetStepUpGrant();
		return apiFetch<void>("/auth/logout", { method: "POST" });
	},

	stepUp: (body: Schema<"StepUpRequest">) =>
		apiFetch<StepUpGrant>("/auth/step-up", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	/** The options of a registration, with the challenge the browser has to answer (`RegisterStartResponse`). */
	passkeyRegisterStart: () =>
		apiFetch<{ challenge_id: string; options: { publicKey: PublicKeyCreationOptions } }>("/auth/passkey/register/start", {
			method: "POST",
		}),

	passkeyRegisterFinish: (body: { challenge_id: string; name?: string; credential: RegisteredCredential }) =>
		apiFetch<Schema<"PasskeyResponse">>("/auth/passkey/register/finish", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	/** The options of a sign-in, for the passkeys of `email` (`LoginStartResponse`). */
	passkeyLoginStart: (email: string) =>
		apiFetch<{ challenge_id: string; options: { publicKey: PublicKeyRequestOptions } }>("/auth/passkey/login/start", {
			method: "POST",
			body: JSON.stringify({ email }),
		}),

	passkeyLoginFinish: (body: { challenge_id: string; credential: SignedCredential }) =>
		apiFetch<LoginResponse>("/auth/passkey/login/finish", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	passkeyStatus: () => apiFetch<Schema<"PasskeyStatusResponse">>("/auth/passkey/status"),

	enroll2FA: (body: { password: string }) =>
		apiFetch<{ secret: string; qr_svg_b64: string; recovery_codes: string[] }>("/auth/2fa/enroll", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	verify2FA: (body: { code: string }) =>
		apiFetch<{ enabled: boolean }>("/auth/2fa/verify", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	disable2FA: (body: { password: string }) =>
		apiFetch<{ disabled: boolean }>("/auth/2fa/disable", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	generateBackupCodes: (body: { password: string }) =>
		apiFetch<{ recovery_codes: string[] }>("/auth/2fa/backup-codes", {
			method: "POST",
			body: JSON.stringify(body),
		}),
};

// ── Passkeys, the confirmation, the sign-in of the CLI ──────────────────

export type { StepUpGrant };

/** A credential as the browser made it (`RegisterPublicKeyCredential` of `webauthn-rs`). */
export interface RegisteredCredential {
	id: string;
	rawId: string;
	type: "public-key";
	response: { attestationObject: string; clientDataJSON: string; transports?: string[] };
}

/** A credential as the browser signed with it (`PublicKeyCredential` of `webauthn-rs`). */
export interface SignedCredential {
	id: string;
	rawId: string;
	type: "public-key";
	response: { authenticatorData: string; clientDataJSON: string; signature: string; userHandle?: string };
}

/**
 * The options of a registration, as the API answers them (`CreationChallengeResponse` of
 * `webauthn-rs`): `challenge`, `user.id` and each `id` are base64url where the browser wants
 * bytes. `lib/webauthn.ts` converts them.
 */
export interface PublicKeyCreationOptions {
	rp: PublicKeyCredentialRpEntity;
	user: { id: string; name: string; displayName: string };
	challenge: string;
	pubKeyCredParams: PublicKeyCredentialParameters[];
	timeout?: number;
	excludeCredentials?: (Omit<PublicKeyCredentialDescriptor, "id"> & { id: string })[];
	authenticatorSelection?: AuthenticatorSelectionCriteria;
	attestation?: AttestationConveyancePreference;
	extensions?: AuthenticationExtensionsClientInputs;
}

/**
 * The options of a sign-in, as the API answers them (`RequestChallengeResponse`): `challenge` and
 * each `id` are base64url.
 */
export interface PublicKeyRequestOptions {
	challenge: string;
	rpId: string;
	timeout?: number;
	allowCredentials: (Omit<PublicKeyCredentialDescriptor, "id"> & { id: string })[];
	userVerification: UserVerificationRequirement;
	extensions?: AuthenticationExtensionsClientInputs;
}

export const passkeysApi = {
	list: () => apiFetch<Schema<"PasskeyResponse">[]>("/users/me/passkeys"),

	rename: (id: string, name: string) =>
		apiFetch<Schema<"PasskeyResponse">>(`/users/me/passkeys/${id}`, {
			method: "PATCH",
			body: JSON.stringify({ name }),
		}),

	/** Forgets the passkey. The API refuses with a `409` while it is the last way into the account. */
	remove: (id: string) => apiFetch<void>(`/users/me/passkeys/${id}`, { method: "DELETE" }),

	/** Whether the instance lets passkeys be used (`GET` and `PUT /settings/passkeys`). */
	settings: () => apiFetch<{ enabled: boolean }>("/settings/passkeys"),

	setEnabled: (enabled: boolean) =>
		apiFetch<{ enabled: boolean }>("/settings/passkeys", {
			method: "PUT",
			body: JSON.stringify({ enabled }),
		}),
};

export const stepUpApi = {
	/** Whether a destructive action needs the confirmation (`GET` and `PUT /settings/step-up`). */
	settings: () => apiFetch<{ enabled: boolean }>("/settings/step-up"),

	setEnabled: (enabled: boolean) =>
		apiFetch<{ enabled: boolean }>("/settings/step-up", {
			method: "PUT",
			body: JSON.stringify({ enabled }),
		}),
};

/** What a sign-in of the CLI asks for (`CliRequestResponse`). */
export interface CliRequest {
	user_code: string;
	device_name: string;
	scopes: TokenScope[];
	expires_in_days: number | null;
	client_ip: string | null;
	created_at: string;
	expires_at: string;
}

export const cliLoginApi = {
	request: (userCode: string) =>
		apiFetch<CliRequest>(`/auth/cli/request?user_code=${encodeURIComponent(userCode)}`),

	approve: (userCode: string) =>
		apiFetch<{ ok: boolean }>("/auth/cli/approve", {
			method: "POST",
			body: JSON.stringify({ user_code: userCode }),
		}),

	deny: (userCode: string) =>
		apiFetch<{ ok: boolean }>("/auth/cli/deny", {
			method: "POST",
			body: JSON.stringify({ user_code: userCode }),
		}),
};

// ── Password Reset ────────────────────────────────────────────────────

export const passwordResetApi = {
	request: (email: string) =>
		apiFetch<{ ok: boolean }>("/auth/forgot-password", {
			method: "POST",
			body: JSON.stringify({ email }),
		}),

	reset: (token: string, password: string) =>
		apiFetch<{ ok: boolean }>("/auth/reset-password", {
			method: "POST",
			body: JSON.stringify({ token, password }),
		}),
};

// ── User / Profile ────────────────────────────────────────────────────

export type User = Schema<"UserResponse">;

export const usersApi = {
	me: () => apiFetch<User>("/users/me"),

	list: () => apiFetchList<User>("/users"),

	create: (body: { email: string; password: string; first_name?: string; last_name?: string }) =>
		apiFetch<User>("/users", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	updateProfile: (body: { first_name?: string; last_name?: string; email?: string }) =>
		apiFetch<User>("/users/profile", {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	changePassword: (body: { current_password: string; new_password: string }) =>
		apiFetch<{ ok: boolean }>("/users/change-password", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/users/${id}`, { method: "DELETE" }),

	// Sessions (auth-org task — list/revoke signed-in devices)
	listSessions: () => apiFetchList<UserSession>("/users/me/sessions"),

	revokeSession: (id: string) =>
		apiFetchRaw(`/users/me/sessions/${id}`, { method: "DELETE" }),
};

export type UserSession = Schema<"SessionResponse">;

// ── API Keys (profile section) ─────────────────────────────────────────

/** What a token may do (`TokenScope` of `oxploy-domain`); a token never exceeds the rights of its owner. */
export type TokenScope = "read" | "read:sensitive" | "write" | "deploy" | "root";

/** Every scope with what it lets a token do, in the order the API lists them. */
export const TOKEN_SCOPES: { value: TokenScope; label: string; help: string }[] = [
	{ value: "read", label: "Read", help: "Read resources, with the values of variables and secrets masked." },
	{ value: "read:sensitive", label: "Read sensitive", help: "Read resources, with the values of variables and secrets as they are." },
	{ value: "write", label: "Write", help: "Create, change and delete resources, and read as Read does." },
	{ value: "deploy", label: "Deploy", help: "Deploy, start, stop, restart and roll back, and read as Read does." },
	{ value: "root", label: "Root", help: "Everything its owner may." },
];

export interface ApiKey {
	id: string;
	name: string | null;
	prefix: string | null;
	enabled: boolean | null;
	rate_limit_enabled: boolean | null;
	scopes: TokenScope[];
	/** Why the key should be replaced: it was made before scopes existed, and was given `root`. */
	warning?: string;
	expires_at: string | null;
	created_at: string;
	updated_at: string;
}

export interface CreatedApiKey {
	id: string;
	name: string | null;
	prefix: string;
	key: string;
	scopes: TokenScope[];
	expires_at: string | null;
	created_at: string;
}

/** A key as it is made. It gets the `read` scope alone when `scopes` is left out. */
export interface NewApiKey {
	name?: string;
	scopes?: TokenScope[];
	expires_in_days?: number;
	rate_limit_max?: number;
	rate_limit_time_window?: number;
}

export const apiKeysApi = {
	list: () => apiFetchList<ApiKey>("/api-keys"),

	create: (body: NewApiKey) =>
		apiFetch<CreatedApiKey>("/api-keys", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	/** Changes what the body sets: `scopes` replaces the scopes of the key, and `expires_in_days` moves its expiry. */
	update: (id: string, body: { name?: string; enabled?: boolean; scopes?: TokenScope[]; expires_in_days?: number }) =>
		apiFetch<ApiKey>(`/api-keys/${id}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	setEnabled: (id: string, enabled: boolean) =>
		apiFetch<ApiKey>(`/api-keys/${id}`, {
			method: "PATCH",
			body: JSON.stringify({ enabled }),
		}),

	revoke: (id: string) =>
		apiFetchRaw(`/api-keys/${id}/revoke`, { method: "POST" }),

	delete: (id: string) =>
		apiFetchRaw(`/api-keys/${id}`, { method: "DELETE" }),
};

// ── Organizations ──────────────────────────────────────────────────────

export type Organization = Schema<"OrganizationResponse">;

// ── Redirects (proxy-domains task 7; plan task 11) ──────────────────────

export type Redirect = Schema<"RedirectResponse">;

export const redirectsApi = {
	list: () => apiFetchList<Redirect>("/redirects"),

	create: (body: { regex: string; replacement: string; permanent?: boolean; application_id: string }) =>
		apiFetch<Redirect>("/redirects", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	update: (id: string, body: { regex?: string; replacement?: string; permanent?: boolean }) =>
		apiFetch<Redirect>(`/redirects/${id}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	delete: (id: string) => apiFetchRaw(`/redirects/${id}`, { method: "DELETE" }),

	/** Re-apply this redirect's middleware to the live proxy config. */
	generateConfig: (id: string) =>
		apiFetch<{ ok: boolean }>(`/redirects/${id}/generate-config`, { method: "POST" }),
};

/** The OIDC settings of a provider (`SsoOidcConfig`). */
export interface SsoOidcConfig {
	client_id: string;
	client_secret: string;
	authorization_url: string;
	token_url: string;
	userinfo_url?: string;
	scopes?: string;
}

/** The SAML settings of a provider (`SsoSamlConfig`): the metadata, the certificate and the keys are text. */
export interface SsoSamlConfig {
	idp_metadata_xml?: string;
	idp_sso_url?: string;
	idp_certificate?: string;
	sp_entity_id?: string;
	sp_signing_key?: string;
	sp_signing_certificate?: string;
	sp_decryption_key?: string;
	sp_encryption_certificate?: string;
	request_binding?: "redirect" | "post";
	sign_authn_requests?: boolean;
	require_signed_assertions?: boolean;
	require_signed_metadata?: boolean;
	force_authn?: boolean;
	allow_create?: boolean;
	name_id_format?: string;
}

/** What makes an SSO provider: exactly one of `oidc` and `saml`. */
export interface SsoProviderBody {
	provider_id?: string;
	issuer?: string;
	domain?: string;
	organization_id?: string | null;
	oidc?: SsoOidcConfig;
	saml?: SsoSamlConfig;
}

export const ssoApi = {
	getEnforceSso: () => apiFetch<{ enabled: boolean }>("/sso/enforce"),

	setEnforceSso: (enabled: boolean) =>
		apiFetch<{ ok: boolean }>("/sso/enforce", {
			method: "PUT",
			body: JSON.stringify({ enabled }),
		}),

	listProviders: () => apiFetch<SsoProvider[]>("/sso/providers"),

	createProvider: (body: SsoProviderBody) =>
		apiFetch<SsoProvider>("/sso/providers", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	/** Changes what the body sets. An `oidc` or `saml` object replaces the whole settings of that protocol. */
	updateProvider: (providerId: string, body: SsoProviderBody) =>
		apiFetch<SsoProvider>(`/sso/providers/${providerId}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	deleteProvider: (providerId: string) =>
		apiFetchRaw(`/sso/providers/${providerId}`, { method: "DELETE" }),

	/** The origins allowed to embed the panel: its own addresses, and those stored here. */
	getTrustedOrigins: () => apiFetch<{ origins: string[] }>("/sso/trusted-origins"),

	/** Replaces the stored origins; the panel's own addresses are always trusted on top of them. */
	setTrustedOrigins: (origins: string[]) =>
		apiFetch<{ ok: boolean }>("/sso/trusted-origins", {
			method: "PUT",
			body: JSON.stringify({ origins }),
		}),
};

export type OAuthProviderSetting = Schema<"OAuthProviderSettingResponse">;

export const oauthSettingsApi = {
	list: () => apiFetch<OAuthProviderSetting[]>("/settings/oauth"),

	/** Stores what the body sets; a field left out keeps its stored value. */
	upsert: (provider: string, body: Schema<"UpsertOAuthProviderRequest">) =>
		apiFetch<OAuthProviderSetting>(`/settings/oauth/${provider}`, {
			method: "PUT",
			body: JSON.stringify(body),
		}),

	/** Forgets the stored settings; a provider configured through the environment is used again. */
	remove: (provider: string) => apiFetchRaw(`/settings/oauth/${provider}`, { method: "DELETE" }),
};

export const scimApi = {
	listProviders: () => apiFetch<Schema<"ScimProviderResponse">[]>("/scim/providers"),

	/** Answers the new provider with its token, which is shown this once. */
	createProvider: (body: { provider_id: string; organization_id?: string | null }) =>
		apiFetch<Schema<"ScimProviderResponse">>("/scim/providers", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	deleteProvider: (id: string) => apiFetchRaw(`/scim/providers/${id}`, { method: "DELETE" }),
};

export type Invitation = Schema<"InvitationResponse">;

export interface MemberPermissionsBody {
	can_create_projects?: boolean;
	can_access_to_ssh_keys?: boolean;
	can_create_services?: boolean;
	can_delete_projects?: boolean;
	can_delete_services?: boolean;
	can_access_to_docker?: boolean;
	can_access_to_api?: boolean;
	can_access_to_git_providers?: boolean;
	can_access_to_traefik_files?: boolean;
	can_delete_environments?: boolean;
	can_create_environments?: boolean;
	accessed_projects?: string[];
	accessed_environments?: string[];
	accessed_services?: string[];
	accessed_servers?: string[];
	accessed_git_providers?: string[];
}

export type CustomRole = Schema<"CustomRoleResponse">;

export const customRolesApi = {
	list: () => apiFetchList<CustomRole>("/custom-roles"),
	create: (body: Schema<"CreateRoleRequest">) =>
		apiFetch<CustomRole>("/custom-roles", { method: "POST", body: JSON.stringify(body) }),
	update: (id: string, body: { name?: string; description?: string | null; permissions?: string[] | null }) =>
		apiFetch<CustomRole>(`/custom-roles/${id}`, { method: "PATCH", body: JSON.stringify(body) }),
	delete: (id: string) => apiFetch<{ ok: boolean }>(`/custom-roles/${id}`, { method: "DELETE" }),
	statements: () =>
		apiFetch<{ resource_types: string[]; actions: string[] }>("/custom-roles/statements"),
};

export type ServiceUser = Schema<"ServiceUserResponse">;

export const serviceUsersApi = {
	list: (orgId: string) => apiFetchList<ServiceUser>(`/organizations/${orgId}/service-users`),
	create: (orgId: string, body: Schema<"CreateServiceUserRequest">) =>
		apiFetch<ServiceUser>(`/organizations/${orgId}/service-users`, { method: "POST", body: JSON.stringify(body) }),
	update: (orgId: string, userId: string, body: Schema<"UpdateServiceUserRequest">) =>
		apiFetch<ServiceUser>(`/organizations/${orgId}/service-users/${userId}`, { method: "PATCH", body: JSON.stringify(body) }),
	delete: (orgId: string, userId: string) =>
		apiFetch<{ ok: boolean }>(`/organizations/${orgId}/service-users/${userId}`, { method: "DELETE" }),
};

/** The lifecycle controls of an account (IAM-023/027), and stopping an impersonation. */
export const adminUsersApi = {
	ban: (id: string, banReason: string) =>
		apiFetch<{ ok: boolean }>(`/admin/users/${id}/ban`, { method: "POST", body: JSON.stringify({ ban_reason: banReason }) }),
	unban: (id: string) => apiFetch<{ ok: boolean }>(`/admin/users/${id}/unban`, { method: "POST" }),
	forcePasswordReset: (id: string) =>
		apiFetch<{ ok: boolean }>(`/admin/users/${id}/force-password-reset`, { method: "POST" }),
	impersonate: (id: string) => apiFetch<{ ok: boolean }>(`/admin/users/${id}/impersonate`, { method: "POST" }),
	stopImpersonation: () => apiFetch<{ ok: boolean }>("/admin/impersonation/stop", { method: "POST" }),
};

/** Self-service account deletion (IAM-022): the check, the emailed code, and the deletion itself. */
export const accountDeletionApi = {
	check: () => apiFetch<{ can_delete: boolean; blockers: Array<{ organization_id: string; organization_name: string; reason: string }> }>("/users/me/delete-account/check"),
	requestCode: () =>
		apiFetch<{ ok: boolean; message: string; expires_in_seconds: number }>("/users/me/delete-account/request", { method: "POST" }),
	deleteAccount: (code: string) =>
		apiFetch<{ ok: boolean }>("/users/me", { method: "DELETE", body: JSON.stringify({ code }) }),
};

export const organizationsApi = {
	list: () => apiFetchList<Organization>("/organizations"),

	listInvitations: (orgId: string) =>
		apiFetchList<Invitation>(`/organizations/${orgId}/invitations`),

	// NOTE: backend returns {"invitation": {...}, "invite_url": ...}
	// (organization.rs invite_member) — snake_case invite_url.
	inviteMember: (orgId: string, body: { email: string; role?: string }) =>
		apiFetch<{ invitation: { id: string; email: string }; invite_url?: string }>(`/organizations/${orgId}/invitations`, {
			method: "POST",
			body: JSON.stringify(body),
		}),

	revokeInvitation: (orgId: string, invitationId: string) =>
		apiFetchRaw(`/organizations/${orgId}/invitations/${invitationId}`, { method: "DELETE" }),

	/** The members of the organization. Only an admin of it reads them. */
	listMembers: (orgId: string) => apiFetchList<OrgMember>(`/organizations/${orgId}/members`),

	updateMemberRole: (orgId: string, memberId: string, role: string) =>
		apiFetch<{ ok: boolean }>(`/organizations/${orgId}/members/${memberId}/role`, {
			method: "PATCH",
			body: JSON.stringify({ role }),
		}),

	/** Changes what a member may do and reach: the flags and the project, environment, service, server and git-provider ids (IAM-009). */
	updateMemberPermissions: (orgId: string, memberId: string, body: MemberPermissionsBody) =>
		apiFetch<{ ok: boolean }>(`/organizations/${orgId}/members/${memberId}/permissions`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	get: (id: string) => apiFetch<Organization>(`/organizations/${id}`),

	create: (body: { name: string; owner_id: string }) =>
		apiFetch<Organization>("/organizations", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	update: (id: string, body: { name?: string }) =>
		apiFetch<Organization>(`/organizations/${id}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/organizations/${id}`, { method: "DELETE" }),
};

// ── Projects ──────────────────────────────────────────────────────────

export type Project = Schema<"ProjectResponse">;

export const onboardingApi = {
	status: () => apiFetch<{ completed: boolean; completed_at: string | null }>("/projects/onboarding/status"),

	complete: () =>
		apiFetch<{ ok: boolean }>("/projects/onboarding/complete", { method: "POST" }),
};

export const projectsApi = {
	duplicate: (id: string, name: string) =>
		apiFetch<Project>(`/projects/${id}/duplicate`, {
			method: "POST",
			body: JSON.stringify({ name }),
		}),

	list: (organizationId?: string) => {
		const params = organizationId ? `?organization_id=${organizationId}` : "";
		return apiFetchList<Project>(`/projects${params}`);
	},

	get: (id: string) => apiFetch<Project>(`/projects/${id}`),

	create: (body: { name: string; description?: string }) =>
		apiFetch<Project>("/projects", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	update: (id: string, body: { name?: string; description?: string }) =>
		apiFetch<Project>(`/projects/${id}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/projects/${id}`, { method: "DELETE" }),
};

// ── Environments ──────────────────────────────────────────────────────

export type Environment = Schema<"EnvironmentResponse">;

/**
 * Read the stored `KEY=VALUE` lines into an object. Follows the server's own
 * parser: comments and blank lines are skipped, and one pair of surrounding
 * quotes is removed.
 */
export function parseEnvLines(text: string): Record<string, string> {
	const result: Record<string, string> = {};
	for (const raw of text.split("\n")) {
		const line = raw.trim();
		if (!line || line.startsWith("#")) continue;
		const eq = line.indexOf("=");
		if (eq <= 0) continue;
		let value = line.slice(eq + 1).trim();
		const first = value[0];
		if (value.length >= 2 && (first === '"' || first === "'") && value.at(-1) === first) {
			value = value.slice(1, -1);
		}
		result[line.slice(0, eq).trim()] = value;
	}
	return result;
}

export const environmentsApi = {
	list: (projectId: string) =>
		apiFetchList<Environment>(`/projects/${projectId}/environments`),

	create: (projectId: string, body: { name: string }) =>
		apiFetch<Environment>(`/projects/${projectId}/environments`, {
			method: "POST",
			body: JSON.stringify(body),
		}),
};

// ── Applications ──────────────────────────────────────────────────────

export interface AppMonitoringSample {
	timestamp: string;
	cpu_percent: number;
	memory_bytes: number;
	memory_limit_bytes: number;
	network_rx_bytes: number;
	network_tx_bytes: number;
}

/**
 * An application as `GET /applications/{id}` answers it. The limits (J-16) are strings on the
 * wire, never numbers.
 */
export type Application = Schema<"ApplicationResponse">;

/**
 * The body of `PATCH /applications/{id}`: `UpdateApplicationRequest` of
 * `core/crates/oxploy-api/src/routers/application.rs`, which the document types only as an
 * object. A field left out keeps the stored value.
 */
export type UpdateApplicationRequest = Partial<Application> & {
	/** The build secrets as a JSON object of name to value. A request carries them; the answer does not send them back. */
	build_secrets?: string | null;
	owner?: string;
	repository?: string;
	custom_git_url?: string;
	custom_git_branch?: string;
	is_preview_deployments_active?: boolean;
	/** `null` is no limit; `0` keeps no preview. */
	preview_limit?: number | null;
	preview_require_collaborator_permissions?: boolean;
	is_pr_deployments_public_enabled?: boolean;
	preview_url_template?: string | null;
};

/** The body of `POST /applications/{id}/clone` (`CloneResourceRequest`), which the document gives no schema. */
export interface CloneApplicationBody {
	name?: string;
	app_name?: string;
	target_environment_id?: string;
	target_server_id?: string;
	target_network_id?: string;
	copy_volume_data?: boolean;
}

/**
 * The transfer `POST /applications/{id}/move-server` answers with. The document types the answer
 * only as an object, so the fields the application page shows are declared here.
 */
export interface TransferSummary {
	id: string;
	status: string;
	phase: string;
	error?: string | null;
}

export const applicationsApi = {
	list: () => apiFetchList<Application>("/applications"),

	/** One-click nginx welcome service (apps-builds task 12). */
	nginxQuickstart: (environmentId: string, serverId?: string) =>
		apiFetch<Record<string, unknown>>("/applications/nginx-quickstart", {
			method: "POST",
			body: JSON.stringify({ environment_id: environmentId, server_id: serverId }),
		}),

	/** Per-app rolling monitoring samples (servers-monitoring task 4);
	 * mirrors oxploy_monitoring::storage::MonitoringSample. */
	monitoring: (id: string) =>
		apiFetch<AppMonitoringSample[]>(`/applications/${id}/monitoring`),

	listByEnv: (envId: string) =>
		apiFetchList<Application>(`/applications?environment_id=${envId}`),

	get: (id: string) => apiFetch<Application>(`/applications/${id}`),

	create: (body: { name: string; project_id: string; description?: string; build_type?: string; source_type?: string; repo_url?: string; branch?: string }) =>
		apiFetch<Application>("/applications", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	/** Changes the settings and answers with the application as it is stored. */
	update: (id: string, body: UpdateApplicationRequest) =>
		apiFetch<Application>(`/applications/${id}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	/** Deploys from an uploaded zip archive (SRC-006): the archive is the build context and a deploy is queued. The body names its own content type. */
	upload: (id: string, file: File) => {
		const form = new FormData();
		form.append("file", file);
		return apiFetch<{ job_id: string; deploymentId: string; status: string; size_bytes: number; files: number; directories: number }>(`/applications/${id}/upload`, { method: "POST", body: form, headers: {} });
	},

	delete: (id: string) =>
		apiFetchRaw(`/applications/${id}`, { method: "DELETE" }),

	/** Makes a copy of the application (APP-006): its configuration and its mounts, with no domain. */
	clone: (id: string, body: CloneApplicationBody) =>
		apiFetch<Schema<"CloneResourceResponse">>(`/applications/${id}/clone`, {
			method: "POST",
			body: JSON.stringify(body),
		}),

	/** Moves the application to another environment (APP-004). */
	move: (id: string, targetEnvironmentId: string) =>
		apiFetch<Application>(`/applications/${id}/move`, {
			method: "POST",
			body: JSON.stringify({ target_environment_id: targetEnvironmentId }),
		}),

	/** Moves the application to another server, with its data (APP-005). Answers with the transfer it queued. */
	moveServer: (id: string, body: Schema<"MoveServerRequest">) =>
		apiFetch<TransferSummary>(`/applications/${id}/move-server`, {
			method: "POST",
			body: JSON.stringify(body),
		}),

	deploy: (id: string) =>
		apiFetch<{ ok: boolean }>(`/applications/${id}/deploy`, { method: "POST" }),

	stop: (id: string) =>
		apiFetch<{ ok: boolean }>(`/applications/${id}/stop`, { method: "POST" }),

	start: (id: string) =>
		apiFetch<{ ok: boolean }>(`/applications/${id}/start`, { method: "POST" }),

	redeploy: (id: string) =>
		apiFetch<{ ok: boolean }>(`/applications/${id}/redeploy`, { method: "POST" }),

	reload: (id: string) =>
		apiFetch<{ ok: boolean }>(`/applications/${id}/reload`, { method: "POST" }),

	/** Cancel every deployment of the application still queued. One a worker is running is left alone. */
	cleanQueues: (id: string) =>
		apiFetch<CleanQueuesResult>(`/applications/${id}/clean-queues`, { method: "POST" }),

	/** Delete every deployment of the application but the newest; a queued one among them has its job cancelled first. */
	clearDeployments: (id: string) =>
		apiFetch<ClearDeploymentsResult>(`/applications/${id}/clear-deployments`, { method: "POST" }),

	getEnvironment: (id: string) =>
		apiFetch<{ env: string }>(`/applications/${id}/environment`),

		saveEnvironment: (id: string, envVars: Record<string, string>) =>
			apiFetch<{ ok: boolean }>(`/applications/${id}/save-environment`, {
				method: "POST",
				body: JSON.stringify({ env_vars: envVars }),
			}),
};

// ── Builds ────────────────────────────────────────────────────────────

/** The builders a build resource may name (`BuildType` of `oxploy-domain`), as the API spells them. */
export const BUILD_TYPES = [
	{ value: "dockerfile", label: "Dockerfile", multiPlatform: true },
	{ value: "nixpacks", label: "Nixpacks", multiPlatform: false },
	{ value: "static", label: "Static", multiPlatform: true },
	{ value: "railpack", label: "Railpack", multiPlatform: true },
	{ value: "heroku_buildpacks", label: "Heroku buildpacks", multiPlatform: false },
	{ value: "paketo_buildpacks", label: "Paketo buildpacks", multiPlatform: false },
] as const;

export type BuildType = (typeof BUILD_TYPES)[number]["value"];

/** Where the files of a build come from (`BuildSourceType` of `oxploy-domain`). */
export type BuildSourceType = "git" | "dockerfile";

/** What a run builds and with which builder (`BuildSpec` of `oxploy-domain`), as `GET /builds` sends it. */
export interface BuildSpec {
	buildType: BuildType;
	sourceType: BuildSourceType;
	repository: string | null;
	branch: string | null;
	buildPath: string | null;
	sshKeyId: string | null;
	dockerfileContent: string | null;
	dockerfile: string | null;
	dockerBuildStage: string | null;
	dockerContextPath: string | null;
	/** A JSON list of `[name, value]` pairs, as an application's column keeps them. */
	buildArgs: string | null;
	buildSecrets: string | null;
	env: string | null;
	cleanCache: boolean;
	isDebugEnabled: boolean;
	createEnvFile: boolean;
	includeSourceCommitInBuild: boolean;
	injectBuildArgsToDockerfile: boolean;
	railpackVersion: string | null;
	herokuVersion: string | null;
	installCommand: string | null;
	buildCommand: string | null;
	startCommand: string | null;
	staticImage: string | null;
	customNginxConfiguration: string | null;
	publishDirectory: string | null;
	isStaticSpa: boolean;
	shallowClone: boolean;
	lfs: boolean;
	submodules: boolean;
}

/** How the image of a version is tagged (`TagRules` of `oxploy-domain`). */
export interface TagRules {
	versionMajor: number;
	versionMinor: number;
	versionPatch: number;
	autoIncrement: boolean;
	includeVersionTags: boolean;
	includeLatestTag: boolean;
	includeCommitTag: boolean;
	imageTag: string | null;
}

/** A build resource (BLD-019) as `GET /builds` answers it (`BuildResponse`). */
export interface Build {
	id: string;
	name: string;
	description: string | null;
	environmentId: string;
	buildServerId: string | null;
	builderId: string | null;
	registryId: string | null;
	imageName: string | null;
	config: BuildSpec;
	/** Empty for the platform of the daemon that builds. */
	platforms: string[];
	tagRules: TagRules;
	latestVersion: string | null;
	latestImage: string | null;
	latestCommit: string | null;
	created_at: string;
	updated_at: string;
}

/** A version a run of a build produced (`BuildVersion` of `oxploy-jobs`), as `GET /builds/{id}/versions` answers it. */
export interface BuildVersion {
	job_id: string;
	version: string;
	image: string;
	tags: string[];
	commit: string | null;
	finished_at: string | null;
	duration_ms: number;
}

/** The runs of one month of a build (BLD-023), as `GET /builds/{id}/stats` answers them. */
export interface BuildMonthlyStats {
	month: string;
	builds: number;
	build_errors: number;
	build_ms: number;
	last_run_at: string | null;
	last_run_ms: number | null;
}

/** A builder a build may run on (BLD-022), as `GET /builders` answers it (`BuilderResponse`). */
export interface Builder {
	id: string;
	name: string;
	description: string | null;
	/** `server`, or `aws`. */
	builder_type: string;
	server_id: string | null;
	has_credentials: boolean;
}

export const buildersApi = {
	list: () => apiFetchList<Builder>("/builders"),
};

export const buildsApi = {
	/** The builds of one environment. */
	listByEnv: (environmentId: string) =>
		apiFetchList<Build>(`/builds?environment_id=${environmentId}`),

	get: (id: string) => apiFetch<Build>(`/builds/${id}`),

	/** Makes a build. The name is its image name where `imageName` is left out. */
	create: (body: {
		name: string;
		description?: string;
		environmentId: string;
		buildServerId?: string | null;
		builderId?: string | null;
		registryId?: string | null;
		imageName?: string | null;
		config: Partial<BuildSpec>;
		platforms?: string[];
		tagRules?: Partial<TagRules>;
	}) =>
		apiFetch<Build>("/builds", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	/**
	 * Changes a build. `config` and `tagRules` each replace what was stored as a whole; a field
	 * left out of the others is unchanged, and `null` clears one that can be empty.
	 */
	update: (
		id: string,
		body: {
			description?: string;
			buildServerId?: string | null;
			builderId?: string | null;
			registryId?: string | null;
			imageName?: string | null;
			config?: BuildSpec;
			platforms?: string[];
			tagRules?: TagRules;
		},
	) =>
		apiFetch<Build>(`/builds/${id}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	/** Forgets a build. The API answers `409` while a run of it waits or while an application follows it. */
	delete: (id: string) => apiFetch<void>(`/builds/${id}`, { method: "DELETE" }),

	/** Runs the build: answers with the job that was queued. One run of a build is queued at a time. */
	run: (id: string) =>
		apiFetch<{ job_id: string; status: string }>(`/builds/${id}/deploy`, { method: "POST" }),

	/** The versions the runs produced, the newest first. */
	versions: (id: string) => apiFetchList<BuildVersion>(`/builds/${id}/versions`),

	/** The runs of one month, as `YYYY-MM`; the current month when left out. */
	stats: (id: string, month?: string) =>
		month
			? apiFetch<BuildMonthlyStats>(`/builds/${id}/stats?month=${encodeURIComponent(month)}`)
			: apiFetch<BuildMonthlyStats>(`/builds/${id}/stats`),

	/** The log of one run of the build. */
	runLogs: (id: string, jobId: string) =>
		apiFetch<{ logs: string; logPath: string }>(`/builds/${id}/runs/${jobId}/logs`),
};

// ── Compose ────────────────────────────────────────────────────────────

export interface Compose {
	id: string;
	name: string;
	app_name: string;
	description: string | null;
	compose_status: string;
	compose_source_type: string;
	compose_content: string | null;
	environment_id: string;
	server_id: string | null;
	repo_url: string | null;
	branch: string | null;
	created_at: string;
	updated_at: string;
	/** The compose files applied after the compose file, in order (CMP-017). */
	compose_files: string[];
	/** A deploy starts nothing where no service changed since the last one (CMP-018). */
	only_if_changed: boolean;
	/** The compose file deploys exactly as given, with no labels or networks (CMP-013). */
	raw_mode: boolean;
	/** The compose command that builds the images before the stack starts (CMP-012); empty when the start command builds. */
	build_command: string;
}

/** The fields of `PATCH /compose/{id}` that shape a deploy (CMP-012, CMP-013, CMP-017, CMP-018). */
export interface ComposeOptions {
	compose_files?: string[];
	only_if_changed?: boolean;
	raw_mode?: boolean;
	build_command?: string;
}

/** What a one-off run of a service printed (`POST /compose/{id}/services/{service}/run`). */
export interface ServiceRun {
	ok: boolean;
	service: string;
	exit_code: number;
	stdout: string;
	stderr: string;
}

export const composeApi = {
	list: () => apiFetchList<Compose>("/compose"),

	listByEnv: (envId: string) =>
		apiFetchList<Compose>(`/compose?environment_id=${envId}`),

	get: (id: string) => apiFetch<Compose>(`/compose/${id}`),

	create: (body: { name: string; project_id: string; description?: string; compose_source_type?: string; compose_content?: string }) =>
		apiFetch<Compose>("/compose", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	update: (id: string, body: { name?: string; description?: string; compose_content?: string } & ComposeOptions) =>
		apiFetch<Compose>(`/compose/${id}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	/**
	 * Runs a command once in a service, as `docker compose run --rm` does: a new container with
	 * the service's image, environment, volumes and networks (CMP-019). The words of `command`
	 * reach the service's entrypoint as arguments. A command that exits non-zero is refused, and
	 * the answer repeats what it printed.
	 */
	runService: (id: string, service: string, command: string[]) =>
		apiFetch<ServiceRun>(`/compose/${id}/services/${encodeURIComponent(service)}/run`, {
			method: "POST",
			body: JSON.stringify({ command }),
		}),

	/**
	 * Saves an edit of a file of a Git-backed compose as a commit, pushed to the compose's branch
	 * with its credentials (CMP-020). `path` is the compose file when left out. Answers the commit
	 * and the branch; a compose that holds its file in Oxploy is refused.
	 */
	commit: (id: string, body: Schema<"CommitComposeRequest">) =>
		apiFetch<{ commit: string; branch: string }>(`/compose/${id}/commit`, {
			method: "POST",
			body: JSON.stringify(body),
		}),

	// J-26 companion: BE UpdateComposeRequest (routers/compose.rs:327) has NO
	// env_vars — compose env vars are saved via POST /compose/{id}/
	// save-environment (mod.rs:342, SaveEnvironmentRequest) instead.
	/** The variables of the compose as `KEY=VALUE` lines; `masked` is set when every value is a mask. */
	getEnvironment: (id: string) =>
		apiFetch<{ env: string; masked?: boolean }>(`/compose/${id}/environment`),

	saveEnvironment: (id: string, envVars: Record<string, string>) =>
		apiFetch<{ ok: boolean }>(`/compose/${id}/save-environment`, {
			method: "POST",
			body: JSON.stringify({ env_vars: envVars }),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/compose/${id}`, { method: "DELETE" }),

	deploy: (id: string) =>
		apiFetch<{ ok: boolean }>(`/compose/${id}/deploy`, { method: "POST" }),

	/** Cancel every deployment of the compose still queued. One a worker is running is left alone. */
	cleanQueues: (id: string) =>
		apiFetch<CleanQueuesResult>(`/compose/${id}/clean-queues`, { method: "POST" }),

	/** Delete every deployment of the compose but the newest; a queued one among them has its job cancelled first. */
	clearDeployments: (id: string) =>
		apiFetch<ClearDeploymentsResult>(`/compose/${id}/clear-deployments`, { method: "POST" }),

	stop: (id: string) =>
		apiFetch<{ ok: boolean }>(`/compose/${id}/stop`, { method: "POST" }),

	start: (id: string) =>
		apiFetch<{ ok: boolean }>(`/compose/${id}/start`, { method: "POST" }),

	/**
	 * The compose file Docker was given or would be given (CMP-040): its services are named as
	 * Docker knows them, with the suffix of a randomized compose.
	 */
	convertedCompose: (id: string) =>
		apiFetch<{ composeFile: string }>(`/compose/${id}/converted-compose`),

	/** Start, stop or restart one service of the stack, on the server of the compose (CMP-014). */
	serviceAction: (id: string, service: string, action: ServiceAction) =>
		apiFetch<{ ok: boolean; service: string; action: string }>(
			`/compose/${id}/services/${encodeURIComponent(service)}/${action}`,
			{ method: "POST" },
		),
};

export type ServiceAction = "start" | "stop" | "restart";

// ── Templates ──────────────────────────────────────────────────────────

/** Which of the two template formats a catalog entry is (`TemplateFormat` of `oxploy-templates`). */
export type TemplateFormat = "blueprint" | "magic-compose";

/**
 * One template of the catalog as `GET /compose/templates` answers it (`CatalogEntry` of
 * `core/crates/oxploy-templates/src/catalog.rs`), which the document types only as an object.
 * `logo` names a file inside the catalog; no route serves it.
 */
export interface CatalogTemplate {
	format: TemplateFormat;
	id: string;
	name: string;
	description: string;
	version: string | null;
	logo: string;
	links: { github: string | null; website: string | null; docs: string | null };
	tags: string[];
	category: string | null;
}

/** The listing of `GET /compose/templates`: the templates, and how its remote part was got. */
export interface CatalogListing {
	templates: CatalogTemplate[];
	remote: {
		url: string;
		/** `fetched` now, `cached` on disk, or `unavailable`: the bundled templates are listed all the same. */
		status: "fetched" | "cached" | "unavailable";
		fetched_at?: string;
		error?: string;
	};
}

/** What `POST /compose/templates/deploy` answers: the compose it made and the deployment it queued. */
export interface TemplateDeployment {
	composeId: string;
	deploymentId: string;
	status: string;
}

export const templatesApi = {
	list: () => apiFetch<CatalogListing>("/compose/templates"),

	/**
	 * Make a compose from a template of the catalog and queue its deploy, into the
	 * environment and on the server the form chose (P17.S17); without them, the
	 * project's default environment.
	 */
	deploy: (body: {
		name: string;
		project_id: string;
		template_id: string;
		format: TemplateFormat;
		variables?: Record<string, string>;
		environment_id?: string;
		server_id?: string;
	}) =>
		apiFetch<TemplateDeployment>("/compose/templates/deploy", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	/** The SERVICE_* values a template deploy would generate (P17.S17), keeping any the form already holds. */
	generatedValues: (body: {
		template_id: string;
		format: TemplateFormat;
		name?: string;
		variables?: Record<string, string>;
		server_id?: string;
	}) =>
		apiFetch<{ values: Record<string, string>; generated: string[]; domains: Array<{ host: string; port: number | null; service_name: string }> }>(
			"/compose/templates/generated-values",
			{ method: "POST", body: JSON.stringify(body) },
		),
};

// ── Deployments ───────────────────────────────────────────────────────

export interface Deployment {
	id: string;
	title: string;
	description: string | null;
	status: string | null;
	log_path: string | null;
	application_id: string | null;
	compose_id: string | null;
	server_id: string | null;
	is_preview: boolean | null;
	created_at: string;
	started_at: string | null;
	finished_at: string | null;
	error_message: string | null;
}

/** One job of the deployment queue (`QueueJobResponse`): a deployment waiting for a worker, or one a worker is running. Its payload is not sent. */
export type QueueJob = Schema<"QueueJobResponse">;

/** What `POST /applications/{id}/clean-queues` and its compose twin answer: how many queued jobs were cancelled. The document types the answer only as an object. */
export interface CleanQueuesResult {
	ok: boolean;
	cleaned: number;
}

/** What a `clear-deployments` route answers: the queued jobs cancelled for the rows it deleted, and the rows it deleted. */
export interface ClearDeploymentsResult {
	ok: boolean;
	cancelled: number;
	deleted: number;
}

/** What `POST /settings/clean-deployment-queue` answers. */
export interface CleanDeploymentQueueResult {
	status: string;
	cancelled: number;
	message: string;
}

export const deploymentsApi = {
	list: () => apiFetchList<Deployment>("/deployments"),

	/** The deployment queue, oldest first, narrowed by server or application where given. */
	queue: (params?: { server_id?: string; application_id?: string }) => {
		const qs = new URLSearchParams();
		if (params?.server_id) qs.set("server_id", params.server_id);
		if (params?.application_id) qs.set("application_id", params.application_id);
		const query = qs.toString();
		return apiFetchList<QueueJob>(`/deployments/queue${query ? `?${query}` : ""}`);
	},

	listByApp: (appId: string) =>
		apiFetchList<Deployment>(`/deployments?application_id=${appId}`),

	listByCompose: (composeId: string) =>
		apiFetchList<Deployment>(`/deployments?compose_id=${composeId}`),

	get: (id: string) => apiFetch<Deployment>(`/deployments/${id}`),
};

// ── Servers ───────────────────────────────────────────────────────────

export type Server = Schema<"ServerResponse">;

/** One check of a validation (`POST /servers/{id}/validate`), with what it saw. */
export interface ServerCheck {
	name: string;
	passed: boolean;
	/** Why it passed, why it failed, or that it was not run. */
	detail: string;
}

export interface ServerValidation {
	ssh: boolean;
	docker: boolean;
	valid: boolean;
	checks: ServerCheck[];
	/** Why a deploy cannot run on the server, where one cannot. */
	message?: string;
}

/** The audit of a server (SRV-005): what each of its checks says, and its findings. */
export interface ServerSecurityAudit {
	firewall_active: boolean;
	/** What the firewall said, as its status command printed it. */
	firewall_detail: string;
	ssh_password_auth: boolean;
	ssh_root_login: boolean;
	fail2ban: boolean;
	unattended_upgrades: boolean;
	non_root_sudo: boolean;
	findings: string[];
}

/** What the API answers when it puts a job on the queue for a server. */
export interface ServerJob {
	job_id: string;
	status: string;
	server_id: string | null;
}

/** The log of a job of a server and its status, read again while the job runs. */
export interface ServerJobLog {
	logs: string;
	status: string;
}

export const serversApi = {
	list: () => apiFetchList<Server>("/servers"),

	get: (id: string) => apiFetch<Server>(`/servers/${id}`),

	// J-44: BE CreateServerRequest (routers/server.rs:81) has no
	// app_name/docker_path — the BE derives app_name from `name`
	// (server.rs:113) and serde silently drops the extras. Stop sending them.
	create: (body: {
		name: string;
		ip_address: string;
		port: number;
		username: string;
		organization_id: string;
		ssh_key_id?: string | null;
	}) =>
		apiFetch<Server>("/servers", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	update: (id: string, body: {
		name?: string;
		ip_address?: string;
		port?: number;
		username?: string;
		ssh_key_id?: string | null;
	}) =>
		apiFetch<Server>(`/servers/${id}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	// A server a cloud provider made is deleted there only where the body says so (CLD-007);
	// the API refuses the request, with the reason, where the body leaves it out.
	delete: (id: string, body?: { delete_cloud_server: boolean }) =>
		apiFetch<{ ok: boolean; cloud_server_deleted: boolean; cloud_server_note: string | null }>(
			`/servers/${id}`,
			{ method: "DELETE", ...(body ? { body: JSON.stringify(body) } : {}) },
		),

	testConnection: (id: string) =>
		apiFetch<{ ok: boolean; docker_version: string | null }>(`/servers/${id}/test`, { method: "POST" }),

	// Each check of the server on its own (SRV-004).
	validate: (id: string) =>
		apiFetch<ServerValidation>(`/servers/${encodeURIComponent(id)}/validate`, { method: "POST" }),

	securityAudit: (id: string) =>
		apiFetch<ServerSecurityAudit>(`/servers/${encodeURIComponent(id)}/security`),

	// Per-server builds concurrency (servers-monitoring task 6; GET added in
	// backend-gaps round 28)
	getBuildsConcurrency: (id: string) =>
		apiFetch<{ serverId: string; buildsConcurrency: number }>(`/servers/${id}/builds-concurrency`),

	updateBuildsConcurrency: (id: string, buildsConcurrency: number) =>
		apiFetch<{ buildsConcurrency: number }>(`/servers/${id}/builds-concurrency`, {
			method: "PATCH",
			body: JSON.stringify({ builds_concurrency: buildsConcurrency }),
		}),
};

// ── The security and the patching of a server (SRV-006 to SRV-012, SRV-020) ──
//
// The document types each answer below only as an object, so their types are declared here.

export interface Fail2banConfig {
	bantime: number;
	findtime: number;
	maxretry: number;
	/** Addresses and networks never banned. */
	ignoreip: string[];
}

export interface Fail2banJail {
	name: string;
	currently_failed: number;
	currently_banned: number;
	total_banned: number;
}

export interface Fail2banBan {
	ip: string;
	jail: string;
	/** When it was banned, as fail2ban writes it. */
	banned_at: string | null;
	/** When the ban ends; `null` for a permanent ban or where unknown. */
	expires_at: string | null;
	permanent: boolean;
}

export interface Fail2banStatus {
	installed: boolean;
	active: boolean;
	/** Whether the configuration of fail2ban is the one saved from Oxploy. */
	managed_by_oxploy: boolean;
	config: Fail2banConfig;
	jails: Fail2banJail[];
	bans: Fail2banBan[];
	/** Why there is nothing to show, where that is so. */
	message: string | null;
}

export interface ExposedPort {
	protocol: string;
	port: number;
	addresses: string[];
	process: string | null;
	/** The container of Docker that publishes the port, where one does. */
	docker_name: string | null;
	/** What the port serves, where it is a known one. */
	label: string | null;
	/** `critical`, `high`, `medium` or `info`. */
	risk: string;
}

export interface ExposedPorts {
	/** The riskiest first. */
	ports: ExposedPort[];
	ufw: { installed: boolean; active: boolean; default_incoming: string | null };
}

export interface SshSettings {
	password_authentication: boolean;
	/** `yes`, `prohibit-password` or `no`. */
	permit_root_login: string;
	max_auth_tries: number;
}

export interface AuthorizedKey {
	line: number;
	bits: number;
	fingerprint: string;
	comment: string;
	key_type: string;
	/** Whether it is the key Oxploy reaches this server with; that one cannot be removed. */
	used_by_oxploy: boolean;
}

export interface SshSecurity {
	username: string;
	port: number;
	/** The settings as sshd applies them now. */
	settings: SshSettings;
	pubkey_authentication: boolean;
	/** Whether the settings come from the file Oxploy wrote. */
	managed_by_oxploy: boolean;
	authorized_keys: AuthorizedKey[];
}

export interface ActiveSession {
	user: string;
	terminal: string;
	since: string;
	from: string | null;
}

export interface RecentLogin {
	user: string;
	terminal: string;
	from: string;
	when: string;
}

export interface ServerActivity {
	active_sessions: ActiveSession[];
	recent_logins: RecentLogin[];
	failed_logins: { ip: string; attempts: number }[];
	failed_logins_total: number;
	failed_logins_unique_ips: number;
	/** What the failures were read from: 24 hours of the journal, or the end of a log file. */
	failed_logins_window: string;
}

export interface PendingUpdate {
	name: string;
	installed: string | null;
	candidate: string;
	/** Whether the update comes from a security repository; `null` where the manager does not tell. */
	security: boolean | null;
}

export interface PendingUpdates {
	supported: boolean;
	/** `apt`, `dnf`, `zypper`, `pacman` or `apk`. */
	package_manager: string | null;
	os_id: string;
	reboot_required: boolean;
	check_succeeded: boolean;
	error: string | null;
	/** When the check ran, as a Unix time in seconds. */
	checked_at: number | null;
	pending_security_updates: string[];
	reboot_required_by: string[];
	updates: PendingUpdate[];
	total_updates: number;
	/** The packages held back, which an update leaves alone. */
	held: string[];
}

export interface AutomaticSecurityUpdates {
	/** Whether it can be configured on this server. */
	supported: boolean;
	enabled: boolean;
	/** The time of day it runs, as `HH:MM`; `null` where the timer of the distribution keeps its own. */
	time: string | null;
}

export const serverSecurityApi = {
	fail2ban: (serverId: string) =>
		apiFetch<Fail2banStatus>(`/servers/${encodeURIComponent(serverId)}/security/fail2ban`),

	configureFail2ban: (serverId: string, body: Schema<"ConfigureFail2banRequest">) =>
		apiFetch<{ ok: boolean }>(`/servers/${encodeURIComponent(serverId)}/security/fail2ban`, {
			method: "PUT",
			body: JSON.stringify(body),
		}),

	setFail2banEnabled: (serverId: string, enabled: boolean) =>
		apiFetch<{ ok: boolean }>(`/servers/${encodeURIComponent(serverId)}/security/fail2ban/enabled`, {
			method: "POST",
			body: JSON.stringify({ enabled }),
		}),

	// A ban by hand never ends by itself: on every port, until `unban` lifts it.
	ban: (serverId: string, ip: string) =>
		apiFetch<{ ok: boolean }>(`/servers/${encodeURIComponent(serverId)}/security/fail2ban/ban`, {
			method: "POST",
			body: JSON.stringify({ ip }),
		}),

	unban: (serverId: string, jail: string, ip: string) =>
		apiFetch<{ ok: boolean }>(`/servers/${encodeURIComponent(serverId)}/security/fail2ban/unban`, {
			method: "POST",
			body: JSON.stringify({ jail, ip }),
		}),

	exposedPorts: (serverId: string) =>
		apiFetch<ExposedPorts>(`/servers/${encodeURIComponent(serverId)}/security/exposed-ports`),

	ssh: (serverId: string) => apiFetch<SshSecurity>(`/servers/${encodeURIComponent(serverId)}/security/ssh`),

	// The change is committed only by a session opened after it that reaches the server again.
	updateSshSettings: (serverId: string, body: SshSettings) =>
		apiFetch<{ ok: boolean }>(`/servers/${encodeURIComponent(serverId)}/security/ssh/settings`, {
			method: "PUT",
			body: JSON.stringify(body),
		}),

	removeAuthorizedKey: (serverId: string, fingerprint: string) =>
		apiFetch<{ ok: boolean }>(
			`/servers/${encodeURIComponent(serverId)}/security/ssh/authorized-keys/${encodeURIComponent(fingerprint)}`,
			{ method: "DELETE" },
		),

	// Reads the updates waiting, after the lists of packages are refreshed.
	updates: (serverId: string) =>
		apiFetch<PendingUpdates>(`/servers/${encodeURIComponent(serverId)}/security/updates`),

	// Each of the three below puts a job on the queue; its log is read with `jobLog`.
	updatePackage: (serverId: string, packageName: string) =>
		apiFetch<ServerJob>(`/servers/${encodeURIComponent(serverId)}/security/updates/package`, {
			method: "POST",
			body: JSON.stringify({ package: packageName }),
		}),

	updateAllPackages: (serverId: string) =>
		apiFetch<ServerJob>(`/servers/${encodeURIComponent(serverId)}/security/updates/all`, { method: "POST" }),

	reboot: (serverId: string) =>
		apiFetch<ServerJob>(`/servers/${encodeURIComponent(serverId)}/security/reboot`, {
			method: "POST",
			body: JSON.stringify({ confirm: true }),
		}),

	jobLog: (serverId: string, jobId: string) =>
		apiFetch<ServerJobLog>(`/servers/${encodeURIComponent(serverId)}/security/jobs/${encodeURIComponent(jobId)}/logs`),

	automaticUpdates: (serverId: string) =>
		apiFetch<AutomaticSecurityUpdates>(`/servers/${encodeURIComponent(serverId)}/security/updates/automatic`),

	configureAutomaticUpdates: (serverId: string, body: Schema<"ConfigureAutomaticUpdatesRequest">) =>
		apiFetch<{ ok: boolean }>(`/servers/${encodeURIComponent(serverId)}/security/updates/automatic`, {
			method: "PUT",
			body: JSON.stringify(body),
		}),

	activity: (serverId: string) =>
		apiFetch<ServerActivity>(`/servers/${encodeURIComponent(serverId)}/security/activity`),

	disconnectSession: (serverId: string, terminal: string, banIp: string | null) =>
		apiFetch<{ ok: boolean }>(
			`/servers/${encodeURIComponent(serverId)}/security/sessions/${encodeURIComponent(terminal)}/disconnect`,
			{ method: "POST", body: JSON.stringify({ banIp }) },
		),

	terminalControls: (serverId: string) =>
		apiFetch<Schema<"TerminalControls">>(`/servers/${encodeURIComponent(serverId)}/security/terminal`),

	updateTerminalControls: (serverId: string, body: Schema<"UpdateTerminalControlsRequest">) =>
		apiFetch<Schema<"TerminalControls">>(`/servers/${encodeURIComponent(serverId)}/security/terminal`, {
			method: "PUT",
			body: JSON.stringify(body),
		}),
};

// ── Cloud providers (CLD-001 to CLD-007) ───────────────────────────────

/** What the provider can be asked through a token (P17.S07); the document types these answers only as an object. */
export interface CloudRegion {
	name: string;
	city: string;
	country: string;
}

export interface CloudServerSize {
	name: string;
	cores: number;
	memory_mb: number;
	disk_gb: number;
	architecture: string;
	regions: string[];
}

export interface CloudImage {
	name: string;
	os: string;
	version: string | null;
	architecture: string;
}

export interface CloudProviderSshKey {
	id: string;
	name: string;
	public_key: string;
}

/** What the provider says of a server it made (`GET /servers/{id}/cloud`). */
export interface ServerCloud {
	server_id: string;
	provider: string | null;
	provider_server_id: string | null;
	region: string | null;
	size: string | null;
	image: string | null;
	cloud_init_script_id: string | null;
	/** `creating`, `provisioning`, `ready` or `failed`. */
	provision_status: string | null;
	provision_error: string | null;
	status: string | null;
	/** In seconds since the epoch. */
	status_checked_at: number | null;
	name_at_provider: string | null;
	ipv4: string | null;
	created_at_provider: string | null;
	/** Why the provider could not be asked now, where it could not. */
	check_error: string | null;
}

export const CLOUD_PROVIDERS: { value: string; label: string }[] = [
	{ value: "hetzner", label: "Hetzner" },
	{ value: "vultr", label: "Vultr" },
	{ value: "digitalocean", label: "DigitalOcean" },
	{ value: "hostinger", label: "Hostinger" },
];

export const cloudProvidersApi = {
	tokens: () => apiFetch<Schema<"TokenResponse">[]>("/cloud-providers/tokens"),

	// The provider is asked of the token before it is stored, so a refused one comes back under `token`.
	createToken: (body: Schema<"CreateTokenRequest">) =>
		apiFetch<Schema<"TokenResponse">>("/cloud-providers/tokens", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	updateToken: (id: string, body: Schema<"UpdateTokenRequest">) =>
		apiFetch<Schema<"TokenResponse">>(`/cloud-providers/tokens/${encodeURIComponent(id)}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	deleteToken: (id: string) =>
		apiFetch<{ ok: boolean }>(`/cloud-providers/tokens/${encodeURIComponent(id)}`, { method: "DELETE" }),

	validateToken: (id: string) =>
		apiFetch<{ id: string; provider: string; valid: boolean }>(
			`/cloud-providers/tokens/${encodeURIComponent(id)}/validate`,
			{ method: "POST" },
		),

	regions: (id: string) =>
		apiFetch<CloudRegion[]>(`/cloud-providers/tokens/${encodeURIComponent(id)}/regions`),

	sizes: (id: string, region: string) =>
		apiFetch<CloudServerSize[]>(`/cloud-providers/tokens/${encodeURIComponent(id)}/sizes?region=${encodeURIComponent(region)}`),

	images: (id: string) =>
		apiFetch<CloudImage[]>(`/cloud-providers/tokens/${encodeURIComponent(id)}/images`),

	sshKeys: (id: string) =>
		apiFetch<CloudProviderSshKey[]>(`/cloud-providers/tokens/${encodeURIComponent(id)}/ssh-keys`),

	// Answers `202` with the job that makes the server and provisions it.
	createServer: (body: Schema<"CreateCloudServerRequest">) =>
		apiFetch<{ job_id: string; server: { id: string; name: string } }>("/cloud-providers/servers", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	serverCloud: (serverId: string) =>
		apiFetch<ServerCloud>(`/servers/${encodeURIComponent(serverId)}/cloud`),

	// Starts making the server one of Oxploy's again, where that failed.
	retryProvision: (serverId: string) =>
		apiFetch<{ job_id: string }>(`/servers/${encodeURIComponent(serverId)}/cloud/provision`, { method: "POST" }),

	provisionLog: (serverId: string, jobId: string) =>
		apiFetch<ServerJobLog>(`/servers/${encodeURIComponent(serverId)}/cloud/jobs/${encodeURIComponent(jobId)}/logs`),

	initScripts: () => apiFetch<Schema<"ScriptSummary">[]>("/cloud-init-scripts"),

	// With the script, for the form that edits it.
	getInitScript: (id: string) =>
		apiFetch<Schema<"ScriptResponse">>(`/cloud-init-scripts/${encodeURIComponent(id)}`),

	createInitScript: (body: Schema<"CreateInitScriptRequest">) =>
		apiFetch<Schema<"ScriptResponse">>("/cloud-init-scripts", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	updateInitScript: (id: string, body: Schema<"UpdateInitScriptRequest">) =>
		apiFetch<Schema<"ScriptResponse">>(`/cloud-init-scripts/${encodeURIComponent(id)}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	deleteInitScript: (id: string) =>
		apiFetch<{ ok: boolean }>(`/cloud-init-scripts/${encodeURIComponent(id)}`, { method: "DELETE" }),
};

// ── Docker ──────────────────────────────────────────────────────────────

export interface DockerContainerSummary {
	Id: string;
	Names: string[];
	Image: string;
	State: string;
	Status: string;
	Created: number;
	Ports: Array<{ IP: string; PrivatePort: number; PublicPort: number; Type: string }>;
}

export interface DockerImageSummary {
	Id: string;
	RepoTags: string[];
	Created: number;
	Size: number;
}

export interface DockerNetworkSummary {
	Id: string;
	Name: string;
	Driver: string;
	Scope: string;
	Attachable: boolean;
}

export interface DockerVolumeSummary {
	Name: string;
	Driver: string;
	Mountpoint: string;
}

export const dockerApi = {
	containers: () => apiFetchList<DockerContainerSummary>("/docker/containers"),
	images: () => apiFetchList<DockerImageSummary>("/docker/images"),
	networks: () => apiFetchList<DockerNetworkSummary>("/docker/networks"),
	volumes: () => apiFetchList<DockerVolumeSummary>("/docker/volumes"),

	startContainer: (id: string) =>
		apiFetch<{ ok: boolean }>(`/docker/containers/${id}/start`, { method: "POST" }),

	stopContainer: (id: string) =>
		apiFetch<{ ok: boolean }>(`/docker/containers/${id}/stop`, { method: "POST" }),

	restartContainer: (id: string) =>
		apiFetch<{ ok: boolean }>(`/docker/containers/${id}/restart`, { method: "POST" }),

	removeContainer: (id: string) =>
		apiFetchRaw(`/docker/containers/${id}`, { method: "DELETE" }),

	inspect: (id: string) =>
		apiFetch<Record<string, unknown>>(`/docker/container/${id}`),

	getConfig: (id: string) =>
		apiFetch<Record<string, unknown>>(`/docker/containers/${id}`),

	// plan task 5 — Events / Disk Usage / Health tabs
	events: (sinceSecs = 300, limit = 100) =>
		apiFetch<{ events: Record<string, unknown>[]; count: number }>(
			`/docker/events?since=${sinceSecs}&limit=${limit}`,
		),

	health: () => apiFetch<{ healthy: boolean; version: string | null }>("/docker/health"),

	diskUsage: () => apiFetch<Record<string, unknown>>("/settings/docker-disk-usage"),

	// plan task 15 — container file explorer (servers-monitoring task 9).
	// list/read/write/delete share the exec-result envelope {stdout,...}.
	files: (id: string, path = "/") =>
		apiFetch<{ containerId: string; path: string; exitCode: number; stdout: string; stderr: string }>(
			`/docker/containers/${id}/files?path=${encodeURIComponent(path)}`,
		),

	// NOTE: explore_container_read returns the file body under `content`
	// (docker.rs json!({"content": result.stdout})) — NOT stdout.
	// J-23: a non-zero exitCode means the read failed (e.g. `cat` on a
	// directory); surface an error instead of rendering the exec result
	// (pre-fix, stderr from the tty exec) as the file body.
	fileRead: async (id: string, path: string) => {
		const result = await apiFetch<{
			containerId: string;
			path: string;
			exitCode: number;
			content: string;
		}>(`/docker/containers/${id}/file?path=${encodeURIComponent(path)}`);
		if (result.exitCode !== 0) {
			throw new Error(`failed to read ${path} (exit code ${result.exitCode})`);
		}
		return result;
	},

	fileWrite: (id: string, path: string, content: string) =>
		apiFetch<{ ok: boolean }>(`/docker/containers/${id}/file?path=${encodeURIComponent(path)}`, {
			method: "PUT",
			body: JSON.stringify({ content, base64: false }),
		}),

	fileDelete: (id: string, path: string) =>
		apiFetchRaw(`/docker/containers/${id}/file?path=${encodeURIComponent(path)}`, { method: "DELETE" }),

	uploadFile: (id: string, destPath: string, file: Blob) =>
		apiFetchRaw(`/docker/containers/${id}/upload?path=${encodeURIComponent(destPath)}`, {
			method: "POST",
			body: file,
		}),
};

// ── Monitoring ────────────────────────────────────────────────────────

export type HostStats = Schema<"HostStatsResponse">;

export const monitoringApi = {
	hostStats: () => apiFetch<HostStats>("/monitoring/host"),
	// The fleet (OBS-010): GET /monitoring/fleet answers the latest values
	// of every server and totals over those that report
	// (routers/metrics.rs FleetResponse).
	fleet: () => apiFetch<Fleet>("/monitoring/fleet"),
	// The containers of one server the panel keeps readings of (OBS-009),
	// and the readings of one of them, by its short id or its name.
	containerHistory: (serverId: string) =>
		apiFetch<ContainerHistoryList>(
			`/servers/${encodeURIComponent(serverId)}/containers/metrics`,
		),
	containerPoints: (
		serverId: string,
		container: string,
		range?: { from?: number; to?: number },
	) => {
		const query = new URLSearchParams();
		if (range?.from !== undefined) query.set("from", String(range.from));
		if (range?.to !== undefined) query.set("to", String(range.to));
		const suffix = query.toString() ? `?${query.toString()}` : "";
		return apiFetch<ContainerHistory>(
			`/servers/${encodeURIComponent(serverId)}/containers/${encodeURIComponent(container)}/metrics${suffix}`,
		);
	},
};

// Backend wire format for GET /monitoring/fleet (routers/metrics.rs
// FleetResponse). A server that does not report has `null` values.
export type FleetServer = Schema<"FleetServer">;

export type FleetTotals = Schema<"FleetTotals">;

export type Fleet = Schema<"FleetResponse">;

// Backend wire format for GET /servers/{id}/containers/metrics.
export interface ContainerSeries {
	id: string;
	name: string;
	points: number;
	last_at: number;
}

export interface ContainerHistoryList {
	server_id: string;
	retention_secs: number;
	containers: ContainerSeries[];
	message: string | null;
}

// Backend wire format for GET /servers/{id}/containers/{container}/metrics.
export interface ContainerPoint {
	timestamp: number;
	cpu_percent: number;
	memory_bytes: number;
	memory_limit_bytes: number;
	network_rx_bytes: number;
	network_tx_bytes: number;
}

export interface ContainerHistory {
	server_id: string;
	retention_secs: number;
	history: { id: string; name: string; points: ContainerPoint[] };
}

// ── The log drain of a server (OBS-014 to OBS-017) ──────────────────────
//
// The document types each answer below only as an object, so their types are declared here
// from `routers/log_drain.rs` and `oxploy_infra::server::log_drain`.

/** Which drain a server sends to. `none` saves no drain and runs no container. */
export type LogDrainKind = "none" | "axiom" | "newrelic" | "cloudwatch" | "custom";

/** A container Oxploy manages on a server, as its Docker daemon describes it. */
export interface ManagedContainer {
	name: string;
	image: string | null;
	running: boolean;
	status: string | null;
	restart_count: number;
	started_at: string | null;
	exit_code: number | null;
}

/** What `GET`, `PUT` and `DELETE /servers/{id}/log-drain` answer. */
export interface LogDrainStatus {
	server_id: string;
	kind: LogDrainKind;
	/** The settings of the drain as saved, under the name of its kind; each key is whether there is one. `null` where none are saved. */
	settings: Record<string, Record<string, string | boolean | null>> | null;
	/** The drain container as last read; `null` where there is none, or where the server could not be reached to read it. */
	container: ManagedContainer | null;
	/** The label a service of a compose file opts in with, set to `true`. */
	resource_label: string;
	/** What did not go as asked: the settings are saved, but the drain may not run. */
	warning: string | null;
	/** What a save or a removal did. */
	message: string | null;
}

/** The settings of one kind of drain, by the name the API refuses a field under, as `kind.field`. */
export type LogDrainSettings = Record<string, string>;

export const LOG_DRAIN_KINDS: { value: LogDrainKind; label: string }[] = [
	{ value: "none", label: "None: send nothing and run no drain" },
	{ value: "axiom", label: "Axiom" },
	{ value: "newrelic", label: "New Relic Logs" },
	{ value: "cloudwatch", label: "Amazon CloudWatch Logs" },
	{ value: "custom", label: "A Fluent Bit config of my own" },
];

export const logDrainApi = {
	status: (serverId: string) =>
		apiFetch<LogDrainStatus>(`/servers/${encodeURIComponent(serverId)}/log-drain`),

	/** Saves the drain and runs it from its settings. A key left out of `settings` keeps the one saved. */
	save: (serverId: string, kind: LogDrainKind, settings: LogDrainSettings) =>
		apiFetch<LogDrainStatus>(`/servers/${encodeURIComponent(serverId)}/log-drain`, {
			method: "PUT",
			body: JSON.stringify(kind === "none" ? { kind } : { kind, [kind]: settings }),
		}),

	/** Removes the drain from the server, then forgets its settings, with their keys. */
	remove: (serverId: string) =>
		apiFetch<LogDrainStatus>(`/servers/${encodeURIComponent(serverId)}/log-drain?confirm=true`, {
			method: "DELETE",
		}),
};

// ── Telemetry providers (OBS-018) ───────────────────────────────────────
//
// Declared by hand, as above, from `routers/telemetry_provider.rs`.

export type TelemetryKind =
	| "otlp"
	| "loki"
	| "prometheus_remote_write"
	| "new_relic"
	| "influxdb"
	| "datadog"
	| "aws_cloudwatch"
	| "splunk_hec"
	| "elasticsearch"
	| "betterstack";

export type TelemetrySignal = "logs" | "metrics";

/** Whether a field of the settings of a backend is needed: always, only with a signal, or never. */
export type TelemetryNeeded = "always" | "logs" | "metrics" | "never";

export interface TelemetryField {
	/** The name of the field, as the request spells it and as the API names it when it refuses it. */
	name: string;
	label: string;
	needed: TelemetryNeeded;
	/** The field holds a key: it is encrypted at rest, and an answer only says whether there is one. */
	key: boolean;
}

/** One kind of backend, and what its settings are (`GET /telemetry/providers/types`). */
export interface TelemetryType {
	kind: TelemetryKind;
	label: string;
	signals: TelemetrySignal[];
	key_fields: string[];
	fields: TelemetryField[];
}

export interface TelemetryProvider {
	id: string;
	organization_id: string;
	name: string;
	kind: TelemetryKind;
	signals: TelemetrySignal[];
	/** Whether the provider ships. */
	enabled: boolean;
	/** The settings as saved, with each key replaced by whether there is one. */
	settings: Record<string, string | boolean | null>;
	created_at: number;
}

/** A provider, and what changing or removing it did to the collectors that sent to it. */
export interface TelemetryChange extends TelemetryProvider {
	warning: string | null;
	/** Whether the collector of a server was started again from the change. */
	reapplied: boolean;
}

/** How the collector of a server is (`GET /telemetry/providers/servers`, `PUT` and `DELETE /servers/{id}/telemetry`). */
export interface TelemetryServer {
	server_id: string;
	name: string;
	ip_address: string;
	telemetry_provider_ids: string[];
	/** `running`, `not-running`, `stopped` (there is none), or `unknown` (the server could not be asked). */
	status: "running" | "not-running" | "stopped" | "unknown";
	container: ManagedContainer | null;
	warning: string | null;
	message: string | null;
}

export interface TelemetryProviderBody {
	name: string;
	kind: TelemetryKind;
	signals: TelemetrySignal[];
	enabled: boolean;
	/** The settings of the backend; a key left out keeps the one saved. */
	settings: Record<string, string>;
}

export const telemetryApi = {
	types: () => apiFetchList<TelemetryType>("/telemetry/providers/types"),
	list: () => apiFetchList<TelemetryProvider>("/telemetry/providers"),

	create: (body: TelemetryProviderBody) =>
		apiFetch<TelemetryProvider>("/telemetry/providers", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	update: (id: string, body: TelemetryProviderBody) =>
		apiFetch<TelemetryChange>(`/telemetry/providers/${encodeURIComponent(id)}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	remove: (id: string) =>
		apiFetch<TelemetryChange>(`/telemetry/providers/${encodeURIComponent(id)}`, { method: "DELETE" }),

	/** Every server and how its collector is. Each server is asked, so the answer waits for it. */
	servers: () => apiFetchList<TelemetryServer>("/telemetry/providers/servers"),

	/** Asks a backend whether it takes what would be sent to it, before the provider is saved. */
	test: (body: { kind: TelemetryKind; signals: TelemetrySignal[]; settings: Record<string, string> }) =>
		apiFetch<Schema<"TestResponse">>("/telemetry/providers/test", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	// An empty JSON body, not none: the route reads its optional body as JSON and
	// refuses a bodyless request with a content type (UI-047).
	testSaved: (id: string) =>
		apiFetch<Schema<"TestResponse">>(`/telemetry/providers/${encodeURIComponent(id)}/test`, {
			method: "POST",
			body: JSON.stringify({}),
		}),

	/** Chooses the providers a server sends to, and runs its collector from them. */
	deploy: (serverId: string, providerIds: string[]) =>
		apiFetch<TelemetryServer>(`/servers/${encodeURIComponent(serverId)}/telemetry`, {
			method: "PUT",
			body: JSON.stringify({ provider_ids: providerIds }),
		}),

	/** Stops a server sending: its collector is removed, and its choice forgotten. */
	removeOnServer: (serverId: string) =>
		apiFetch<TelemetryServer>(`/servers/${encodeURIComponent(serverId)}/telemetry`, { method: "DELETE" }),
};

// ── Access Logs ─────────────────────────────────────────────────────────

export interface AccessLog {
	id: string;
	time: string;
	service: string;
	method: string;
	path: string;
	status: number;
	latency: number;
	ip: string;
}

export interface AccessLogSummary {
	total_requests: number;
	success_rate: number;
	error_count: number;
	avg_latency_ms: number;
	top_services: Array<{ service: string; count: number }>;
	status_distribution: Record<string, number>;
}

export interface AccessLogParams {
	status?: string;
	/** The endpoint has no method parameter, so `list` keeps only rows of this method. */
	method?: string;
	search?: string;
	startDate?: string;
	endDate?: string;
	page?: number;
	perPage?: number;
	sort?: string;
}

export interface AccessLogResponse {
	data: AccessLog[];
	page: number;
	per_page: number;
	total: number;
	total_pages: number;
}

// Backend wire format for GET /monitoring/access-logs (routers/monitoring.rs
// AccessLogsResponse + oxploy-monitoring AccessLogEntry). Mapped into the
// UI-facing AccessLog/AccessLogResponse shapes below.
interface AccessLogEntryWire {
	timestamp: string;
	service_name: string | null;
	router_name: string | null;
	request_method: string;
	request_path: string;
	status_code: number;
	duration_ms: number;
	client_ip: string;
}

interface AccessLogsResponseWire {
	data: AccessLogEntryWire[];
	total_count: number;
}

// Backend wire format for GET /settings/requests/active and POST
// /settings/requests/toggle (routers/settings.rs AccessLogSwitchResponse).
export interface AccessLogSwitch {
	enabled: boolean;
	proxy_type: "traefik" | "caddy" | "none";
	request_log_on: boolean;
	change?: "added" | "removed" | "unchanged";
	proxy_restarted?: boolean;
	warning?: string | null;
	message?: string | null;
}

// Backend wire format for GET /monitoring/access-logs/summary.
interface AccessLogSummaryWire {
	total_requests: number;
	avg_duration_ms: number;
	status_counts: { info: number; success: number; redirect: number; client: number; server: number };
	top_hosts: Array<{ host: string; count: number }>;
}

// FE sort key -> backend `sort_by` field (routers/monitoring.rs
// AccessLogsQuery: timestamp | status_code | duration_ms).
const SORT_FIELD_MAP: Record<string, string> = {
	time: "timestamp",
	status: "status_code",
	latency: "duration_ms",
};

// FE status filter value -> backend status-range identifier(s).
const STATUS_FILTER_MAP: Record<string, string[]> = {
	"2xx": ["success"],
	"3xx": ["redirect"],
	"4xx": ["client"],
	"5xx": ["server"],
};

export const accessLogsApi = {
	list: async (params?: AccessLogParams): Promise<AccessLogResponse> => {
		const qs = new URLSearchParams();
		if (params?.status && STATUS_FILTER_MAP[params.status]) {
			for (const s of STATUS_FILTER_MAP[params.status]) qs.append("status", s);
		}
		if (params?.search) qs.set("search", params.search);
		if (params?.startDate) qs.set("start", params.startDate);
		if (params?.endDate) qs.set("end", params.endDate);
		// Backend paging is 0-based.
		if (params?.page) qs.set("pageIndex", String(params.page - 1));
		if (params?.perPage) qs.set("pageSize", String(params.perPage));
		if (params?.sort) {
			// FE sort keys -> backend sort_by fields (AccessLogsQuery).
			const field = SORT_FIELD_MAP[params.sort.replace(/^-/, "")];
			if (field) {
				qs.set("sortBy", field);
				qs.set("sortDesc", params.sort.startsWith("-") ? "true" : "false");
			}
		}
		const query = qs.toString();
		const wire = await apiFetch<AccessLogsResponseWire>(
			`/monitoring/access-logs${query ? `?${query}` : ""}`,
		);
		const perPage = params?.perPage ?? 50;
		const total = wire.total_count ?? 0;
		const rows = (wire.data ?? []).map((e) => ({
			id: `${e.timestamp}-${e.status_code}-${e.request_path}`,
			time: e.timestamp,
			service: e.service_name ?? e.router_name ?? "-",
			method: e.request_method,
			path: e.request_path,
			status: e.status_code,
			latency: e.duration_ms,
			ip: e.client_ip,
		}));
		return {
			data: params?.method
				? rows.filter((row) => row.method.toUpperCase() === params.method?.toUpperCase())
				: rows,
			page: params?.page ?? 1,
			per_page: perPage,
			total,
			total_pages: Math.max(1, Math.ceil(total / perPage)),
		};
	},

	summary: async (): Promise<AccessLogSummary> => {
		const wire = await apiFetch<{ summary: AccessLogSummaryWire }>(
			"/monitoring/access-logs/summary",
		);
		const s = wire.summary;
		const total = s?.total_requests ?? 0;
		const errors = (s?.status_counts.client ?? 0) + (s?.status_counts.server ?? 0);
		return {
			total_requests: total,
			success_rate: total > 0 ? ((total - errors) / total) * 100 : 0,
			error_count: errors,
			avg_latency_ms: s?.avg_duration_ms ?? 0,
			top_services: (s?.top_hosts ?? []).map((h) => ({ service: h.host, count: h.count })),
			status_distribution: {
				"1xx": s?.status_counts.info ?? 0,
				"2xx": s?.status_counts.success ?? 0,
				"3xx": s?.status_counts.redirect ?? 0,
				"4xx": s?.status_counts.client ?? 0,
				"5xx": s?.status_counts.server ?? 0,
			},
		};
	},
};

// ── Schedules ─────────────────────────────────────────────────────────

export interface Schedule {
	id: string;
	name: string;
	cron_expression: string;
	schedule_type: string;
	/** Linked application/compose id ("app_..." / "cmp_..."); empty for commands. */
	service_id: string;
	command: string | null;
	enabled: boolean;
	created_at: string;
}

export const schedulesApi = {
	list: () => apiFetchList<Schedule>("/schedules"),

	create: (body: {
		name: string;
		cron_expression: string;
		schedule_type: string;
		service_id: string;
		command?: string;
		enabled?: boolean;
	}) =>
		apiFetch<Schedule>("/schedules", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	update: (id: string, body: {
		name?: string;
		cron_expression?: string;
		command?: string;
		enabled?: boolean;
	}) =>
		apiFetch<Schedule>(`/schedules/${id}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/schedules/${id}`, { method: "DELETE" }),

	/** Trigger immediately (proxy-domains task 12); returns deploymentId/logPath
	 * for application/compose schedules. */
	run: (id: string) =>
		apiFetch<{ deploymentId?: string; logPath?: string }>(`/schedules/${id}/run`, { method: "POST" }),
};

// ── Backups ──────────────────────────────────────────────────────────

export interface Backup {
	id: string;
	app_name?: string;
	service_type: string;
	destination_id?: string;
	schedule: string | null;
	enabled: boolean;
	database?: string;
	prefix?: string;
	keep_latest_count?: number | null;
	/** Engine discriminator — web-server backups round-trip as
	 * service_type "database" + database_type "WebServer" (backup.rs). */
	database_type?: string;
}

export interface CreateBackupBody {
	service_type: string;
	service_id: string;
	database?: string;
	schedule?: string;
	retention?: number;
	bucket?: string;
	access_key?: string;
	secret_key?: string;
	endpoint?: string;
	region?: string;
	/** An existing S3 destination; without it, the inline credentials above make one. */
	destination_id?: string;
	/** A second S3 destination that receives a copy after the primary upload (BAK-013). */
	replica_destination_id?: string;
	/** For a PostgreSQL backup: keep a continuous archive of WAL in the destination (P08.S05). */
	wal_archiving?: boolean;
}

/** What `PATCH /backups/{id}` takes. Every field is optional; an empty `replica_destination_id` removes the replica. */
export interface UpdateBackupBody {
	schedule?: string;
	enabled?: boolean;
	keep_latest_count?: number;
	destination_id?: string;
	prefix?: string;
	database?: string;
	wal_archiving?: boolean;
	replica_destination_id?: string;
}

// ── Health monitor, agent and traffic (P17.S22) ─────────────────────

export type HealthMonitor = Schema<"HealthMonitorResponse">;
export type HealthResult = Schema<"HealthResultResponse">;

export const healthMonitorApi = {
	get: (appId: string) => apiFetch<HealthMonitor>(`/applications/${appId}/health-monitor`),
	update: (appId: string, body: { failure_threshold?: number; max_restarts?: number; interval_secs?: number }) =>
		apiFetch<HealthMonitor>(`/applications/${appId}/health-monitor`, { method: "PUT", body: JSON.stringify(body) }),
	remove: (appId: string) =>
		apiFetch<{ ok: boolean }>(`/applications/${appId}/health-monitor?confirm=true`, { method: "DELETE" }),
	results: (appId: string, limit = 50) =>
		apiFetchList<HealthResult>(`/applications/${appId}/health-monitor/results?limit=${limit}`),
};

/** The metrics agent of a server (`AgentStatus`, which the document types only as an object). */
export interface AgentStatusView {
	server_id: string;
	token_issued: boolean;
	token_issued_at: number | null;
	panel_url: string | null;
	interval_secs: number;
	last_push_at: number | null;
	agent_version: string | null;
	container: { name: string; image: string | null; running: boolean; status: string | null; restart_count: number } | null;
	warning: string | null;
	token: string | null;
	message: string | null;
}

export const agentApi = {
	get: (serverId: string) => apiFetch<AgentStatusView>(`/servers/${encodeURIComponent(serverId)}/agent`),
	install: (serverId: string, body: { panel_url?: string; interval_secs?: number }) =>
		apiFetch<AgentStatusView>(`/servers/${encodeURIComponent(serverId)}/agent/install`, { method: "POST", body: JSON.stringify(body) }),
	upgrade: (serverId: string) =>
		apiFetch<AgentStatusView>(`/servers/${encodeURIComponent(serverId)}/agent/upgrade`, { method: "POST" }),
	rotateToken: (serverId: string) =>
		apiFetch<AgentStatusView>(`/servers/${encodeURIComponent(serverId)}/agent/token/rotate`, { method: "POST" }),
	revokeToken: (serverId: string) =>
		apiFetch<AgentStatusView>(`/servers/${encodeURIComponent(serverId)}/agent/token/revoke`, { method: "POST", body: JSON.stringify({ confirm: true }) }),
};

/** The traffic settings of a server (`ServerTrafficResponse`, typed only as an object in the document). */
export interface ServerTrafficSettings {
	server_id: string | null;
	enabled: boolean;
	ip_mode: string;
	trusted_proxies: string[];
	proxy_type: string;
	access_log: string;
	log_offset: number;
	collected_at: string | null;
	warning: string | null;
	message: string | null;
}

/** One counted traffic row list entry of a resource's traffic summary. */
export interface TrafficEntry { value: string; requests: number; bytes_out: number }

/** What `GET /applications/{id}/traffic` and `GET /compose/{id}/traffic` answer (the summary flattened). */
export interface ResourceTraffic {
	resource_type: string;
	resource_id: string;
	server_id: string | null;
	analytics_enabled: boolean;
	ip_mode: string;
	grain: string;
	overview: { requests: number; bytes_in: number; bytes_out: number; s2xx: number; s3xx: number; s4xx: number; s5xx: number };
	top_hosts: TrafficEntry[];
	top_paths: TrafficEntry[];
	top_countries: TrafficEntry[];
	top_visitors: TrafficEntry[];
	unique_visitors: number;
}

export type ObsSettings = {
	id: string;
	project_id: string;
	enabled: boolean;
	otel_enabled: boolean;
	analytics_enabled: boolean;
	error_tracking_enabled: boolean;
	replay_enabled: boolean;
	revenue_enabled: boolean;
	log_search_enabled: boolean;
	ingest_key: string | null;
	revenue_secret_set: boolean;
	revenue_provider: string;
	monthly_budget_bytes: number;
	ingest_bytes_month: number;
	dropped_events: number;
	retention_days: number;
	replay_retention_days: number;
	mask_replay: boolean;
	hash_ips: boolean;
	filter_bots: boolean;
};

export type ObsTraceRow = { trace_id: string; span_count: number; name: string; service_name: string | null; duration_ns: number; has_error: boolean; has_genai: boolean; genai_model?: string | null; genai_input_tokens?: number | null; genai_output_tokens?: number | null; genai_total_tokens?: number | null; genai_cost?: number | null; start_unix_nano: number };
export type ObsDashboard = { id: string; name: string; definition: Record<string, unknown>; created_at: string; updated_at: string };
export type ObsErrorGroup = { id: string; title: string; culprit: string; level: string; count: number; status: string; last_seen: string };
export type ObsMonitor = { id: string; name: string; url: string; enabled: boolean; last_status: string | null; last_status_code: number | null; last_checked_at: string | null };
export type ObsAlarm = { id: string; kind: string; name: string; severity: string; status: string; message: string; fired_at: string };
export type ObsAnalyticsSummary = { totals: { pageviews: number; visitors: number; sessions: number; events: number; bot_events: number; bot_events_filtered: number }; pages: { name: string; count: number }[]; sources: { name: string; count: number }[] };

export const observabilityApi = {
	settings: (projectId: string) => apiFetch<ObsSettings>(`/projects/${projectId}/observability`),
	updateSettings: (projectId: string, body: Record<string, unknown>) =>
		apiFetch<ObsSettings>(`/projects/${projectId}/observability`, { method: "PUT", body: JSON.stringify(body) }),
	traces: (projectId: string) =>
		apiFetch<{ traces: ObsTraceRow[] }>(`/projects/${projectId}/observability/traces?limit=100`),
	errors: (projectId: string) =>
		apiFetch<{ groups: ObsErrorGroup[] }>(`/projects/${projectId}/observability/errors`),
	updateErrorGroup: (projectId: string, groupId: string, status: string) =>
		apiFetch(`/projects/${projectId}/observability/errors/${groupId}`, { method: "PATCH", body: JSON.stringify({ status }) }),
	logs: (projectId: string, q: string) =>
		apiFetch<{ logs: { id: string; body: string; severity_text: string; service_name: string | null; ingested_at: string }[] }>(
			`/projects/${projectId}/observability/logs?limit=100${q ? `&q=${encodeURIComponent(q)}` : ""}`,
		),
	analytics: (projectId: string) =>
		apiFetch<ObsAnalyticsSummary>(`/projects/${projectId}/observability/analytics`),
	monitors: (projectId: string) =>
		apiFetch<{ monitors: ObsMonitor[] }>(`/projects/${projectId}/observability/monitors`),
	createMonitor: (projectId: string, body: { name: string; url: string; interval_secs: number }) =>
		apiFetch<ObsMonitor>(`/projects/${projectId}/observability/monitors`, { method: "POST", body: JSON.stringify(body) }),
	checkMonitor: (projectId: string, monitorId: string) =>
		apiFetch(`/projects/${projectId}/observability/monitors/${monitorId}/check`, { method: "POST" }),
	alarms: (projectId: string) =>
		apiFetch<{ alarms: ObsAlarm[] }>(`/projects/${projectId}/observability/alarms`),
	silenceAlarm: (projectId: string, alarmId: string) =>
		apiFetch(`/projects/${projectId}/observability/alarms/${alarmId}/silence`, { method: "POST", body: JSON.stringify({ silence_secs: 3600 }) }),
	revenue: (projectId: string) =>
		apiFetch<{ totals_by_currency: Record<string, number>; count: number }>(`/projects/${projectId}/observability/revenue`),
	requests: (projectId: string) =>
		apiFetch<{ stats_by_route: { method: string; route: string; count: number; errors: number; avg_latency_ms: number }[] }>(`/projects/${projectId}/observability/requests`),
	dashboards: (projectId: string) =>
		apiFetch<{ dashboards: ObsDashboard[] }>(`/projects/${projectId}/observability/dashboards`),
	createDashboard: (projectId: string, body: { name: string; definition: Record<string, unknown> }) =>
		apiFetch<ObsDashboard>(`/projects/${projectId}/observability/dashboards`, { method: "POST", body: JSON.stringify(body) }),
	deleteDashboard: (projectId: string, dashboardId: string) =>
		apiFetch(`/projects/${projectId}/observability/dashboards/${dashboardId}`, { method: "DELETE" }),
};


export interface AppServiceSettings {
	id: string;
	project_id: string;
	enabled: boolean;
	service_token?: string | null;
	kv_enabled: boolean;
	kv_database_id?: string | null;
	kv_quota_bytes: number;
	kv_used_bytes: number;
	blob_enabled: boolean;
	blob_endpoint: string;
	blob_bucket: string;
	blob_region: string;
	blob_access_key_id: string;
	blob_secret_configured: boolean;
	blob_prefix: string;
	blob_quota_bytes: number;
	blob_used_bytes: number;
	email_enabled: boolean;
	email_provider: string;
	smtp_host: string;
	smtp_port: number;
	smtp_username: string;
	smtp_password_configured: boolean;
	smtp_use_tls: boolean;
	from_email: string;
	from_name: string;
	email_domain: string;
	dkim_selector: string;
	dkim_public_key_b64: string;
	dkim_private_key_configured: boolean;
	tracking_enabled: boolean;
	created_at: string;
	updated_at: string;
}
export interface AppEmailMessage { id: string; to: string; from: string; subject: string; status: string; tracking_enabled: boolean; error?: string | null; created_at: string; }
export interface AppFlag { id: string; environment: string; key: string; kind: string; enabled: boolean; percentage: number; description: string; }

export const appServicesApi = {
	settings: (projectId: string) => apiFetch<AppServiceSettings>(`/projects/${projectId}/services`),
	updateSettings: (projectId: string, body: Record<string, unknown>) =>
		apiFetch<AppServiceSettings>(`/projects/${projectId}/services`, { method: "PUT", body: JSON.stringify(body) }),
	generateDkim: (projectId: string) =>
		apiFetch<{ selector: string; dns_name: string; dns_value: string }>(`/projects/${projectId}/services/email/dkim/generate`, { method: "POST" }),
	listMessages: (projectId: string) =>
		apiFetch<{ items: AppEmailMessage[] }>(`/projects/${projectId}/services/email/messages`),
	sendMessage: (projectId: string, body: { to: string; subject: string; text?: string; html?: string }) =>
		apiFetch<AppEmailMessage>(`/projects/${projectId}/services/email/messages`, { method: "POST", body: JSON.stringify(body) }),
	listFlags: (projectId: string, environment?: string) =>
		apiFetch<{ items: AppFlag[] }>(`/projects/${projectId}/services/flags${environment ? `?environment=${encodeURIComponent(environment)}` : ""}`),
	createFlag: (projectId: string, body: { key: string; environment?: string; kind?: string; enabled?: boolean; percentage?: number; description?: string }) =>
		apiFetch<AppFlag>(`/projects/${projectId}/services/flags`, { method: "POST", body: JSON.stringify(body) }),
	updateFlag: (projectId: string, flagId: string, body: Record<string, unknown>) =>
		apiFetch<AppFlag>(`/projects/${projectId}/services/flags/${flagId}`, { method: "PATCH", body: JSON.stringify(body) }),
	deleteFlag: (projectId: string, flagId: string) =>
		apiFetch(`/projects/${projectId}/services/flags/${flagId}`, { method: "DELETE" }),
	listKv: (projectId: string) => apiFetch<{ items: { key: string; value: string; expires_at?: string | null }[] }>(`/projects/${projectId}/services/kv`),
	listBlob: (projectId: string) => apiFetch<{ items: { key: string; content_type: string; size_bytes: number }[] }>(`/projects/${projectId}/services/blob`),
};
export const trafficApi = {
	server: (serverId: string) => apiFetch<ServerTrafficSettings>(`/servers/${encodeURIComponent(serverId)}/traffic`),
	updateServer: (serverId: string, body: { enabled?: boolean; ip_mode?: string; trusted_proxies?: string[] }) =>
		apiFetch<ServerTrafficSettings>(`/servers/${encodeURIComponent(serverId)}/traffic`, { method: "PUT", body: JSON.stringify(body) }),
	application: (appId: string) => apiFetch<ResourceTraffic>(`/applications/${appId}/traffic`),
	compose: (composeId: string) => apiFetch<ResourceTraffic>(`/compose/${composeId}/traffic`),
};

export interface AlertThresholds { cpu_percent?: number | null; memory_percent?: number | null; disk_percent?: number | null }

export const monitoringAdminApi = {
	thresholds: () => apiFetch<{ thresholds: AlertThresholds }>("/monitoring/alert-thresholds"),
	updateThresholds: (thresholds: AlertThresholds) =>
		apiFetch<{ thresholds: AlertThresholds }>("/monitoring/alert-thresholds", { method: "PUT", body: JSON.stringify({ thresholds }) }),
	testAlert: () =>
		apiFetch<{ success: boolean; triggered_alerts: unknown[]; message: string }>("/monitoring/test-alert", { method: "POST" }),
	cleanMonitoring: () => apiFetch<{ status: string; message: string }>("/settings/clean-monitoring", { method: "POST" }),
};

export type ScheduleExecution = Schema<"ScheduleExecutionResponse">;

export const scheduleExecutionsApi = {
	list: (scheduleId: string) => apiFetchList<ScheduleExecution>(`/schedules/${scheduleId}/executions`),
};

export const backupApi = {
	list: () => apiFetchList<Backup>("/backups"),
	/** The backups of one service, by its `app_name`: the name the backup row keeps. */
	listByApp: (appName: string) =>
		apiFetchList<Schema<"BackupResponse">>(`/backups?app_name=${encodeURIComponent(appName)}`),
	get: (id: string) => apiFetch<Backup>(`/backups/${id}`),
	create: (body: CreateBackupBody) =>
		apiFetch<Schema<"BackupResponse">>("/backups", { method: "POST", body: JSON.stringify(body) }),
	update: (id: string, body: UpdateBackupBody) =>
		apiFetch<Schema<"BackupResponse">>(`/backups/${id}`, { method: "PATCH", body: JSON.stringify(body) }),
	delete: (id: string) => apiFetch<{ ok: boolean }>(`/backups/${id}`, { method: "DELETE" }),
	/** Runs a backup now, by the engine the backup is of. */
	manual: (id: string, engine: string) =>
		apiFetch<Schema<"ManualBackupResponse">>(`/backups/${id}/manual/${engine}`, { method: "POST" }),
	/** The runs of one backup, newest first. */
	executions: (id: string) => apiFetchList<Schema<"BackupExecutionResponse">>(`/backups/${id}/executions`),
	/** The files of the backup in its destination. */
	files: (id: string) => apiFetch<Schema<"ListBackupFilesResponse">>(`/backups/${id}/files`),
	/** A link that downloads one file of the backup, or the newest one, with no account for a short time. */
	downloadUrl: (id: string, s3Key?: string) =>
		apiFetch<Schema<"DownloadLinkResponse">>(
			`/backups/${id}/download-url${s3Key ? `?s3_key=${encodeURIComponent(s3Key)}` : ""}`,
		),
	/** Queues the restore of the newest file, or of `s3_key`, and says where its log streams from. */
	restoreWithLogs: (id: string, body: Schema<"RestoreBackupRequest">) =>
		apiFetch<Schema<"RestoreWithLogsResponse">>(`/backups/${id}/restore-with-logs`, {
			method: "POST",
			body: JSON.stringify(body),
		}),
	/** The restore of a ClickHouse or a SQLite backup, which `overwrite` lets replace what the database holds. */
	restoreEngine: (
		id: string,
		engine: "clickhouse" | "sqlite",
		body: Schema<"EngineRestoreRequest">,
	) =>
		apiFetch<Schema<"RestoreWithLogsResponse">>(`/backups/${id}/restore/${engine}`, {
			method: "POST",
			body: JSON.stringify(body),
		}),

	// Web-server backup/restore (plan task 9; wiring-fixes backup dispatch)
	manualWebserver: (id: string) =>
		apiFetch<Schema<"ManualBackupResponse">>(`/backups/${id}/manual/webserver`, { method: "POST" }),

	restoreWebserver: (id: string) =>
		apiFetch<{ ok: boolean }>(`/backups/${id}/restore/webserver`, { method: "POST" }),
};

export type VolumeBackup = Schema<"VolumeBackupResponse">;

// J-15: aligned to BE CreateVolumeBackupRequest (routers/volume_backups.rs:123)
// — prefix/app_name/destination_id are REQUIRED (garde min 1) on the wire;
// omitting them is a 422.
export interface CreateVolumeBackupBody {
	name: string;
	volume_name: string;
	prefix: string;
	service_type: string;
	app_name: string;
	cron_expression: string;
	turn_off?: boolean;
	destination_id: string;
	application_id?: string;
}

export const volumeBackupApi = {
	list: () => apiFetchList<VolumeBackup>("/volume-backups"),
	listByApp: (appId: string) => apiFetchList<VolumeBackup>(`/volume-backups?application_id=${appId}`),
	get: (id: string) => apiFetch<VolumeBackup>(`/volume-backups/${id}`),
	create: (body: CreateVolumeBackupBody) => apiFetch<VolumeBackup>("/volume-backups", { method: "POST", body: JSON.stringify(body) }),
	delete: (id: string) => apiFetch<{ ok: boolean }>(`/volume-backups/${id}`, { method: "DELETE" }),
};

// ── Notifications ─────────────────────────────────────────────────────

/** The name of an event a channel can be turned on for, which is the name of its flag. */
export type NotificationEventKey = keyof Schema<"EventFlags">;

/** Which events a channel receives. Present on every list, detail and PATCH answer, so the page shows what is saved. */
export type NotificationEventFlags = { [Key in NotificationEventKey]: boolean };

export interface Notification extends NotificationEventFlags {
	id: string;
	name: string;
	notification_type: string;
	created_at: string;
}

/** Per-channel create bodies — mirror the typed ChannelRequest structs in
 * core/crates/oxploy-api/src/routers/notification.rs (all 12 provider types). */
export type NotificationChannelBody =
	| { type: "slack"; name: string; webhook_url: string; channel?: string }
	| { type: "discord"; name: string; webhook_url: string; decoration?: boolean }
	| { type: "telegram"; name: string; bot_token: string; chat_id: string; message_thread_id?: string; event_thread_ids?: Record<string, string> }
	| { type: "email"; name: string; smtp_server: string; smtp_port: number; username: string; password: string; from_address: string; to_addresses: string[] }
	| { type: "resend"; name: string; api_key: string; from_address: string; to_addresses: string[] }
	| { type: "gotify"; name: string; server_url: string; app_token: string; priority?: number }
	| { type: "ntfy"; name: string; server_url: string; topic: string; access_token?: string; priority?: number }
	| { type: "mattermost"; name: string; webhook_url: string; channel?: string; username?: string }
	| { type: "pushover"; name: string; user_key: string; api_token: string; priority?: number }
	| { type: "custom"; name: string; endpoint: string; headers?: Record<string, string> }
	| { type: "lark"; name: string; webhook_url: string }
	| { type: "teams"; name: string; webhook_url: string };

export const NOTIFICATION_TYPES = [
	"slack", "discord", "telegram", "email", "resend", "gotify",
	"ntfy", "mattermost", "pushover", "custom", "lark", "teams",
] as const;

// ── DNS providers (proxy-domains task 6) ───────────────────────────────

export type DnsProvider = Schema<"DnsProviderResponse">;

export const DNS_PROVIDER_TYPES = ["cloudflare", "route53", "porkbun", "infomaniak"] as const;

export type DnsProviderType = (typeof DNS_PROVIDER_TYPES)[number];

export interface DnsZone {
	id: string;
	name: string;
	status: string;
}

/** The zones a zone sync stored and the records Oxploy tracks for a provider. */
export type ManagedDnsOverview = Schema<"ManagedDnsOverview">;

export type StoredZone = Schema<"StoredZone">;

export type StoredRecord = Schema<"StoredRecord">;

/** The URL that makes the record of a domain's host where the user signs in to the DNS provider. */
export type DomainConnect = Schema<"DomainConnectResponse">;

/** A record as Cloudflare answers it (`GET /dns-providers/{id}/records`). */
export interface DnsRecord {
	id: string;
	type: string;
	name: string;
	content: string;
	ttl: number | null;
	proxied: boolean | null;
	comment?: string | null;
}

/** The keys of the credentials a DNS provider reads, by its type (`dns_challenge_env` in `core/crates/oxploy-api/src/routers/proxy_sync.rs`). */
export const DNS_CREDENTIAL_KEYS: Record<DnsProviderType, { key: string; label: string; secret: boolean; required?: boolean }[]> = {
	cloudflare: [{ key: "dnsApiToken", label: "API token", secret: true, required: true }],
	route53: [
		{ key: "awsAccessKey", label: "Access key ID", secret: true, required: true },
		{ key: "awsSecretKey", label: "Secret access key", secret: true, required: true },
		{ key: "awsRegion", label: "Region", secret: false },
	],
	porkbun: [
		{ key: "porkbunApiKey", label: "API key", secret: true, required: true },
		{ key: "porkbunSecretApiKey", label: "Secret API key", secret: true, required: true },
	],
	infomaniak: [{ key: "infomaniakToken", label: "API token", secret: true, required: true }],
};

export const dnsProvidersApi = {
	list: () => apiFetchList<DnsProvider>("/dns-providers"),

	create: (body: { name: string; provider_type: string; config: Record<string, string>; organization_id: string }) =>
		apiFetch<DnsProvider>("/dns-providers", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	update: (id: string, body: { name?: string; config?: Record<string, string> }) =>
		apiFetch<DnsProvider>(`/dns-providers/${id}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	delete: (id: string) => apiFetchRaw(`/dns-providers/${id}`, { method: "DELETE" }),

	testConnection: (id: string) =>
		apiFetch<{ ok: boolean }>(`/dns-providers/${id}/test-connection`, { method: "POST" }),

	zones: (id: string) => apiFetch<{ zones: DnsZone[] }>(`/dns-providers/${id}/zones`),

	/** Reads every zone the token of a Cloudflare provider reaches and stores them, so a domain under one of them gets its record made. */
	syncZones: (id: string) =>
		apiFetch<{ synced: number; zones_synced_at: string }>(`/dns-providers/${id}/sync-zones`, {
			method: "POST",
		}),

	/** The zones a zone sync stored and the records Oxploy tracks, which follow a move of a server. */
	managedDns: (id: string) => apiFetch<ManagedDnsOverview>(`/dns-providers/${id}/managed-dns`),

	records: (id: string, zoneId: string) =>
		apiFetch<{ records: DnsRecord[] | null }>(`/dns-providers/${id}/records?zone_id=${encodeURIComponent(zoneId)}`),

	createRecord: (id: string, body: { zone_id: string; type: string; name: string; content: string; ttl?: number; proxied?: boolean }) =>
		apiFetch<{ record: DnsRecord }>(`/dns-providers/${id}/records`, {
			method: "POST",
			body: JSON.stringify(body),
		}),

	/** Changes only the fields it names at the provider; a tracked record is brought up to date with the answer. */
	updateRecord: (id: string, recordId: string, body: { zone_id: string; name?: string; content?: string; ttl?: number; proxied?: boolean; comment?: string }) =>
		apiFetch<{ record: DnsRecord }>(`/dns-providers/${id}/records/${encodeURIComponent(recordId)}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	deleteRecord: (id: string, zoneId: string, recordId: string) =>
		apiFetch<{ ok: boolean }>(`/dns-providers/${id}/records?zone_id=${encodeURIComponent(zoneId)}&record_id=${encodeURIComponent(recordId)}`, {
			method: "DELETE",
		}),
};

// ── Overview (servers-monitoring task 13) ───────────────────────────────

export type OverviewStats = Schema<"OverviewResponse">;

export const overviewApi = {
	stats: () => apiFetch<OverviewStats>("/overview"),
};

// ── Vault providers / Secrets (proxy-domains task 9) ───────────────────

export type VaultProvider = Schema<"VaultProviderResponse">;

export const VAULT_PROVIDER_TYPES = [
	"hashicorp", "infisical", "aws", "doppler", "azure", "scaleway", "phase",
] as const;

export const vaultProvidersApi = {
	list: () => apiFetchList<VaultProvider>("/vault-providers"),

	create: (body: { name: string; provider_type: string; config: Record<string, string>; organization_id: string }) =>
		apiFetch<VaultProvider>("/vault-providers", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	update: (id: string, body: { name?: string; config?: Record<string, string>; assignments?: unknown }) =>
		apiFetch<VaultProvider>(`/vault-providers/${id}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	delete: (id: string) => apiFetchRaw(`/vault-providers/${id}`, { method: "DELETE" }),

	testConnection: (id: string) =>
		apiFetch<{ ok: boolean }>(`/vault-providers/${id}/test-connection`, { method: "POST" }),

	secretNames: (id: string) =>
		apiFetch<{ names: string[] }>(`/vault-providers/${id}/secrets`),
};

export const notificationsApi = {
	list: () => apiFetchList<Notification>("/notifications"),

	/** Typed per-channel create, with the events the channel receives. Without `events` the
	 * API gives the channel its own choice of events, so the page sends every flag. */
	createChannel: (body: NotificationChannelBody, events?: NotificationEventFlags) => {
		const { type, ...fields } = body;
		return apiFetch<{ notification_id: string; channel_id: string }>(
			`/notifications/${type}`,
			{ method: "POST", body: JSON.stringify(events ? { ...fields, events } : fields) },
		);
	},

	updateEvents: (id: string, flags: Partial<NotificationEventFlags>) =>
		apiFetch<Notification>(`/notifications/${id}`, {
			method: "PATCH",
			body: JSON.stringify(flags),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/notifications/${id}`, { method: "DELETE" }),

	test: (id: string) =>
		apiFetch<{ ok: boolean }>(`/notifications/${id}/test`, { method: "POST" }),

	/** Sends a test message to every channel and answers the tally (NTF-004). */
	testAll: () =>
		apiFetch<{ total: number; sent: number; failed: number; results: Array<{ sent: boolean; message: string; notification_id: string; notification_type: string }> }>(
			"/notifications/test-all",
			{ method: "POST" },
		),

	/** Changes a Telegram channel, including the thread of each event (NTF-026). The bot token is never read back, so it is asked again here. */
	updateTelegram: (id: string, body: { name: string; bot_token: string; chat_id: string; message_thread_id?: string; event_thread_ids?: Record<string, string> }) =>
		apiFetch<Notification>(`/notifications/telegram/${id}`, { method: "PATCH", body: JSON.stringify(body) }),
};

// ── Notification routes, coverage and weekly digest (P17.S23) ───────

export type NotificationRoute = Schema<"NotificationRouteResponse">;
export type DigestSettings = Schema<"DigestSettingsResponse">;

/** The weekly digest preview (`WeeklyDigestResponse`, typed only as an object in the document). */
export interface WeeklyDigest {
	window_start: string;
	window_end: string;
	deployments: { total: number; succeeded: number; failed: number; other: number };
	backups: { total: number; succeeded: number; failed: number; total_bytes: number };
	alerts: { opened: number; resolved: number; closed: number; currently_open: number };
	servers: { total: number; reachable: number; unreachable: number; high_disk: number };
}

/** What `GET /notifications/routing/coverage` answers (NTF-031). */
export interface RoutingCoverage {
	total_events: number;
	routed_count: number;
	unrouted_count: number;
	unrouted_events: string[];
	any_channel_configured: boolean;
}

export const notificationRoutesApi = {
	list: () => apiFetchList<NotificationRoute>("/notifications/routes"),
	create: (body: Schema<"CreateNotificationRouteRequest">) =>
		apiFetch<NotificationRoute>("/notifications/routes", { method: "POST", body: JSON.stringify(body) }),
	update: (id: string, body: Schema<"UpdateNotificationRouteRequest">) =>
		apiFetch<NotificationRoute>(`/notifications/routes/${id}`, { method: "PATCH", body: JSON.stringify(body) }),
	delete: (id: string) => apiFetch<{ ok: boolean }>(`/notifications/routes/${id}`, { method: "DELETE" }),
	coverage: () => apiFetch<RoutingCoverage>("/notifications/routing/coverage"),
};

export const digestApi = {
	settings: () => apiFetch<DigestSettings>("/notifications/digest/settings"),
	updateSettings: (body: Schema<"UpdateDigestSettingsRequest">) =>
		apiFetch<DigestSettings>("/notifications/digest/settings", { method: "PATCH", body: JSON.stringify(body) }),
	preview: () => apiFetch<WeeklyDigest>("/notifications/digest/preview"),
	sendNow: () =>
		apiFetch<{ sent: boolean; subscribed: number; delivered: number; digest: WeeklyDigest }>(
			"/notifications/digest/send",
			{ method: "POST" },
		),
};

// ── Registry ──────────────────────────────────────────────────────────

export interface Registry {
	id: string;
	registry_name: string;
	image_prefix: string | null;
	username: string;
	registry_url: string;
	registry_type: string;
	organization_id: string;
}

export const registryApi = {
	list: () => apiFetchList<Registry>("/registry"),

	create: (body: {
		registry_name: string;
		registry_url: string;
		registry_type: string;
		username: string;
		password?: string;
		image_prefix?: string;
		organization_id: string;
	}) =>
		apiFetch<Registry>("/registry", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	update: (id: string, body: {
		registry_name?: string;
		image_prefix?: string;
		username?: string;
		password?: string;
	}) =>
		apiFetch<Registry>(`/registry/${id}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	testConnection: (id: string) =>
		apiFetch<{ ok: boolean }>(`/registry/${id}/test-connection`, { method: "POST" }),

	delete: (id: string) =>
		apiFetchRaw(`/registry/${id}`, { method: "DELETE" }),
};

// ── SSH Keys ──────────────────────────────────────────────────────────

export type SshKey = Schema<"SshKeyResponse">;

export const sshKeysApi = {
	list: () => apiFetchList<SshKey>("/ssh-keys"),

	get: (id: string) => apiFetch<SshKey>(`/ssh-keys/${id}`),

	create: (body: { name: string; description?: string; public_key: string }) =>
		apiFetch<SshKey>("/ssh-keys", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	generate: (body: { name: string; description?: string }) =>
		apiFetch<SshKey>("/ssh-keys/generate", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/ssh-keys/${id}`, { method: "DELETE" }),
};

// ── Git Providers ──────────────────────────────────────────────────

export type GitProvider = Schema<"GitProviderResponse">;

export const gitProvidersApi = {
	list: () => apiFetchList<GitProvider>("/git-providers"),

	// J-6 note: the BE GET /git-providers route accepts only pagination params
	// (no `type` filter), so filtering by provider type happens client-side.
	listByType: async (type: string): Promise<GitProvider[]> =>
		(await gitProvidersApi.list()).filter((p) => p.provider_type === type),

	// J-6: matches BE CreateGitProviderRequest (routers/git_provider.rs):
	// name + provider_type + organization_id + user_id. There is no `url` or
	// `type` field — those silently never persisted.
	create: (body: { name: string; provider_type: string; organization_id: string; user_id: string }) =>
		apiFetch<GitProvider>("/git-providers", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	update: (id: string, body: { name?: string; provider_type?: string; shared_with_organization?: boolean }) =>
		apiFetch<GitProvider>(`/git-providers/${id}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/git-providers/${id}`, { method: "DELETE" }),

	/** Asks the host for the repositories the stored credentials may read. The answer is always `200`: the failure of the connection is the result of the test. */
	test: (id: string) => apiFetch<Schema<"GitProviderTestResponse">>(`/git-providers/${id}/test`, {
		method: "POST",
	}),

	// The GitHub App manifest flow (GIT-010, `core/crates/oxploy-api/src/routers/github_manifest.rs`):
	// the answer of `start` is what a form posts to GitHub from the browser. GitHub then sends the
	// browser to the API's own callback, which stores the App and answers where it is installed.
	startManifest: (id: string, body: Schema<"StartManifestRequest">) =>
		apiFetch<Schema<"ManifestStart">>(`/github/${id}/manifest`, {
			method: "POST",
			body: JSON.stringify(body),
		}),

	/** Where the App of a GitHub provider is installed, for a member who left the flow before installing it. */
	manifestInstallUrl: (id: string) => apiFetch<Schema<"ManifestInstall">>(`/github/${id}/manifest/install`),

	/** What GitHub last said the App of a provider may do, and the permissions Oxploy needs that it lacks. */
	appPermissions: (id: string) => apiFetch<Schema<"GitHubAppPermissions">>(`/github/${id}/permissions`),
};

// ── Git Source (Repositories, Branches, Provider Forms) ────────────

// J-8: normalized repository shape. The BE repo-listing routes return
// provider-specific field names (github/gitea: full_name+default_branch,
// gitlab: path_with_namespace, bitbucket: full_name+main_branch) — they are
// normalized here so the pickers can treat all four providers uniformly.
export interface GitRepository {
	name: string;
	full_name: string;
	url: string;
	private: boolean | null;
	default_branch: string | null;
}

export interface GitBranch {
	name: string;
	commit_sha?: string;
}

interface RawProviderReposResponse {
	repositories: Record<string, unknown>[];
	total: number;
}

function str(v: unknown): string {
	return typeof v === "string" ? v : "";
}

/** Normalize one raw BE repository item per provider (J-8). */
function normalizeRepository(type: string, raw: Record<string, unknown>): GitRepository {
	let fullName = "";
	let url = "";
	let isPrivate: boolean | null = null;
	let defaultBranch: string | null = null;

	if (type === "gitlab") {
		fullName = str(raw.path_with_namespace);
		url = str(raw.http_url_to_repo) || str(raw.ssh_url_to_repo);
		isPrivate = raw.visibility === "private";
		defaultBranch = str(raw.default_branch) || null;
	} else if (type === "bitbucket") {
		fullName = str(raw.full_name);
		// clone_links is an array of {name, href}; prefer the https link.
		const links = Array.isArray(raw.clone_links) ? raw.clone_links : [];
		const https = links.find((l) => str((l as Record<string, unknown>).name).includes("https"));
		url = str((https as Record<string, unknown> | undefined)?.href) || str(raw.clone_url);
		isPrivate = typeof raw.private === "boolean" ? raw.private : null;
		defaultBranch = str(raw.main_branch) || str(raw.default_branch) || null;
	} else {
		// github + gitea share the same item shape.
		fullName = str(raw.full_name);
		url = str(raw.clone_url) || str(raw.ssh_url);
		isPrivate = typeof raw.private === "boolean" ? raw.private : null;
		defaultBranch = str(raw.default_branch) || null;
	}

	const name = fullName.includes("/") ? fullName.split("/").slice(1).join("/") : fullName;
	return { name, full_name: fullName, url, private: isPrivate, default_branch: defaultBranch };
}

export const gitSourceApi = {
	// J-8: BE routes are GET /{github,gitlab,gitea,bitbucket}/repositories
	// (routers/mod.rs:700-714). The old GET
	// /git-providers/{id}/{type}/repositories route never existed. The BE
	// lists repos across all configured providers of that type (no
	// provider-scoped route), so the providerId is not part of the wire.
	getRepositories: async (type: string): Promise<GitRepository[]> => {
		const res = await apiFetch<RawProviderReposResponse>(`/${type}/repositories?per_page=100`);
		return (res.repositories ?? []).map((r) => normalizeRepository(type, r));
	},

	// J-8: BE route is GET /{gitlab,gitea,bitbucket}/{providerId}/branches
	// with ?repo={full name or path}. GitHub has NO branches route — callers
	// use the repository's default_branch instead (handled in the form).
	getBranches: async (providerId: string, type: string, repo: string): Promise<GitBranch[]> => {
		const res = await apiFetch<{ branches: GitBranch[] }>(
			`/${type}/${providerId}/branches?repo=${encodeURIComponent(repo)}`,
		);
		return res.branches ?? [];
	},

	// J-9: the only BE save route for git source is
	// POST /applications/{id}/save-git-provider (routers/application.rs
	// SaveGitProviderRequest). The PUT /applications/{id}/source/{github,
	// gitlab,bitbucket,gitea,git} routes never existed (SPA html-fallback
	// masked them); there is also NO /source/upload route — zip upload is
	// unavailable (see docs/ui-divergence.md).
	saveGitProvider: (
		applicationId: string,
		body: {
			custom_git_url?: string | null;
			custom_git_branch?: string | null;
			custom_git_build_path?: string | null;
			custom_git_ssh_key_id?: string | null;
			watch_paths?: unknown;
			enable_submodules?: boolean;
		},
	) =>
		apiFetch<Application>(`/applications/${applicationId}/save-git-provider`, {
			method: "POST",
			body: JSON.stringify(body),
		}),

	// NOTE: there is no PUT /applications/{id}/source/docker route server-side
	// (the SPA html-fallback used to mask it as success). The working path is
	// PATCH /applications/{id} — docker_image (and registry_url) persist there.
	saveDocker: (applicationId: string, body: { docker_image: string; registry_url?: string | null; username?: string | null; password?: string | null }) =>
		apiFetch<Application>(`/applications/${applicationId}`, {
			method: "PATCH",
			body: JSON.stringify({
				source_type: "docker",
				docker_image: body.docker_image,
				...(body.registry_url ? { registry_url: body.registry_url } : {}),
			}),
		}),
};

// ── Certificates ───────────────────────────────────────────────────

/** An uploaded certificate, as `core/crates/oxploy-api/src/routers/certificate.rs` answers it: paths and ids alone. */
export type Certificate = Schema<"CertificateResponse">;

/** A certificate Let's Encrypt issued, as Traefik's `acme.json` holds it (`AcmeCertificate`, `core/crates/oxploy-traefik/src/acme.rs`). */
export interface AcmeCertificate {
	id: string;
	resolver: string;
	main_domain: string;
	sans: string[];
	store: string | null;
	not_before: string | null;
	expires_at: string | null;
	expires_in_days: number | null;
	expired: boolean;
	expiring_soon: boolean;
	issuer: string | null;
	serial_number: string | null;
	in_use: boolean | null;
}

/** What `GET /servers/{id}/proxy/acme/certificates` answers. */
export interface AcmeCertificates {
	server_id: string | null;
	acme_file_exists: boolean;
	certificates: AcmeCertificate[];
}

export const certificatesApi = {
	list: () => apiFetchList<Certificate>("/certificates"),

	get: (id: string) => apiFetch<Certificate>(`/certificates/${id}`),

	/** Upload a custom certificate (proxy-domains task 4): writes chain.crt/
	 * privkey.key + dynamic certificate.yml. Private key encrypted at rest.
	 * J-51 (run 6): the key field is snake_case like every other wire field
	 * (was the camelCase outlier `privateKey`). */
	upload: (body: {
		name: string;
		certificate_chain: string;
		private_key: string;
		organization_id: string;
		server_id?: string;
	}) =>
		apiFetch<Certificate>("/certificates", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	/** Replaces the chain and the key together, or changes the name or `auto_renew` (DOM-005). */
	update: (id: string, body: Schema<"UpdateCertificateRequest">) =>
		apiFetch<Certificate>(`/certificates/${id}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/certificates/${id}`, { method: "DELETE" }),
};

// ── The proxy of a server, its tunnel and its auth service ────────────

export type ProxyType = "traefik" | "caddy" | "none";

/** What one proxy can honour (`ProxyCapabilities`, `core/crates/oxploy-proxy/src/lib.rs`). */
export interface ProxyCapabilities {
	redirects: boolean;
	basic_auth: boolean;
	path_prefix: boolean;
	strip_path: boolean;
	internal_path: boolean;
	plain_http: boolean;
	wildcard_host: boolean;
	lets_encrypt: boolean;
	custom_certificate: boolean;
	custom_cert_resolver: boolean;
	custom_entrypoint: boolean;
	extra_middlewares: boolean;
	forward_auth: boolean;
	force_https: boolean;
	www_redirect: boolean;
	gzip: boolean;
	add_path_prefix: boolean;
}

/** The proxy a server routes through (`ProxyStatus`, `core/crates/oxploy-api/src/routers/proxy_sync.rs`): `traefik`, `caddy` or `none`. */
export interface ProxyStatus {
	proxy_type: ProxyType;
	capabilities: ProxyCapabilities;
	/** Set when the proxy is `none`: nothing is written on that server. */
	warning: string | null;
	/** The features, as `ProxyFeature` names them, that the proxy cannot honour. */
	unsupported: string[];
}

/** An application of the server whose routes a switch of proxy wrote again, and why it could not when it could not. */
export interface SwitchedApplication {
	application_id: string;
	app_name: string;
	error: string | null;
}

/** A running preview of the server, as `SwitchedApplication` names an application. */
export interface SwitchedPreview extends SwitchedApplication {
	preview_deployment_id: string;
}

/** The routes of the auth service of forward auth after a switch of proxy. */
export interface SwitchedForwardAuth {
	auth_domain: string;
	error: string | null;
}

/** What a switch of proxy did on a server (`ProxySwitch`). */
export interface ProxySwitch {
	previous: ProxyType;
	proxy_type: ProxyType;
	changed: boolean;
	applications: SwitchedApplication[];
	previews: SwitchedPreview[];
	panel: { error: string | null } | null;
	forward_auth: SwitchedForwardAuth | null;
	proxy_container_replaced: boolean | null;
	/** What is left to do by hand, when something is. */
	note: string | null;
}

/** The Cloudflare Tunnel of a server (`TunnelResponse`, `core/crates/oxploy-api/src/routers/cloudflare_tunnel.rs`). */
export interface CloudflareTunnel {
	server_id: string;
	enabled: boolean;
	ssh_via_tunnel: boolean;
	ssh_hostname: string | null;
	container: {
		name: string;
		image: string | null;
		running: boolean;
		status: string | null;
		health: string | null;
		restart_count: number;
		started_at: string | null;
		exit_code: number | null;
	} | null;
	tunnel: {
		id: string;
		name: string;
		account_id: string | null;
		dns_provider_id: string | null;
		hostname: { hostname: string; record_id: string | null } | null;
	} | null;
	/** What did not go as asked: a connector that could not be read, or a record Cloudflare kept. */
	warning: string | null;
	/** What a request did. */
	message: string | null;
}

/** How the auth service of a server stands (`ForwardAuthStatus`, `core/crates/oxploy-api/src/routers/forward_auth.rs`). */
export interface ForwardAuthStatus {
	configured: boolean;
	auth_domain: string | null;
	base_domain: string | null;
	https: boolean;
	certificate_type: string | null;
	certificate_id: string | null;
	custom_cert_resolver: string | null;
	/** The slug of the SSO provider that signs users in. */
	provider_id: string | null;
	sign_in_url: string | null;
	container_status: string | null;
	image: string;
	proxy_type: ProxyType;
	protected_domains: { domain_id: string; host: string; application_id: string }[];
	error: string | null;
	dns_check: DnsCheck | null;
}

/**
 * An SSO provider, as `GET /sso/providers` and `GET /forward-auth/providers` answer it
 * (`SsoProviderResponse`); its secrets are never part of it.
 */
export interface SsoProvider {
	id: string;
	/** The slug its sign-in and callback URLs are made from. */
	provider_id: string;
	protocol: "oidc" | "saml";
	/** OpenID Connect: the issuer URL. SAML: the entity ID of the identity provider. */
	issuer: string;
	/** The email domain it signs in. */
	domain: string;
	organization_id: string | null;
	/** The three addresses of a SAML provider: what its IdP knows the panel as, where it posts assertions, and its metadata. */
	sp_entity_id?: string;
	acs_url?: string;
	metadata_url?: string;
	created_at: string;
}

/** One HTTP router of a Traefik, as the discovery lists it (PRX-021). */
export type DiscoveredRouter = Schema<"DiscoveredRouter">;

/** One backup of `acme.json` (`AcmeSnapshot` of oxploy-traefik). */
export interface AcmeSnapshot {
	name: string;
	created_at: string;
	size_bytes: number;
}

/** What `POST /settings/certificates/check-expiry` answers (DOM-012). */
export interface CertificateExpiryReport {
	checked: number;
	expiring: number;
	alerted: number;
	skipped_servers: number;
}

/** What the import of discovered routers answers (PRX-021). */
export interface ImportRoutersResult {
	imported: Array<{ router: string; domains: Domain[]; middlewares: string[] }>;
	skipped: Array<{ router: string; reason: string }>;
	note: string;
}

export const serverProxyApi = {
	/** `local` names the local host. */
	get: (serverId: string) => apiFetch<ProxyStatus>(`/servers/${encodeURIComponent(serverId)}/proxy`),

	/** Stores the choice, rewrites the routes of everything on the server and replaces the proxy container. `confirm` must be `true`. */
	switch: (serverId: string, body: Schema<"SwitchProxyRequest">) =>
		apiFetch<ProxySwitch>(`/servers/${encodeURIComponent(serverId)}/proxy`, {
			method: "POST",
			body: JSON.stringify(body),
		}),

	/** The certificates Let's Encrypt issued, which only a server that routes through Traefik holds. */
	acmeCertificates: (serverId: string) =>
		apiFetch<AcmeCertificates>(`/servers/${encodeURIComponent(serverId)}/proxy/acme/certificates`),

	/** Deletes one issued certificate: `acme.json` is snapshotted, written again, and Traefik is reloaded. */
	deleteAcmeCertificate: (serverId: string, certId: string) =>
		apiFetch<{ deleted: AcmeCertificate[]; proxy_reloaded: boolean; warning?: string }>(
			`/servers/${encodeURIComponent(serverId)}/proxy/acme/certificates/${encodeURIComponent(certId)}`,
			{
				method: "DELETE",
				body: JSON.stringify({ confirm: true }),
			},
		),

	tunnel: (serverId: string) => apiFetch<CloudflareTunnel>(`/servers/${encodeURIComponent(serverId)}/cloudflare-tunnel`),

	/** Starts `cloudflared` on the server from a token Cloudflare gives, or has Oxploy make the tunnel at Cloudflare through a DNS provider. */
	enableTunnel: (serverId: string, body: Schema<"EnableTunnelRequest">) =>
		apiFetch<CloudflareTunnel>(`/servers/${encodeURIComponent(serverId)}/cloudflare-tunnel/enable`, {
			method: "POST",
			body: JSON.stringify(body),
		}),

	updateTunnel: (serverId: string) =>
		apiFetch<CloudflareTunnel>(`/servers/${encodeURIComponent(serverId)}/cloudflare-tunnel/update`, {
			method: "POST",
		}),

	/** Removes the connector and the token, and a tunnel Oxploy made at Cloudflare. */
	disableTunnel: (serverId: string) =>
		apiFetch<CloudflareTunnel>(`/servers/${encodeURIComponent(serverId)}/cloudflare-tunnel/disable`, {
			method: "POST",
		}),

	forwardAuth: (serverId: string) => apiFetch<ForwardAuthStatus>(`/servers/${encodeURIComponent(serverId)}/forward-auth`),

	forwardAuthProviders: () => apiFetch<SsoProvider[]>("/forward-auth/providers"),

	/** Starts the auth service on the server and routes the auth domain to it. A service already there is replaced. */
	deployForwardAuth: (serverId: string, body: Schema<"DeployForwardAuthRequest">) =>
		apiFetch<ForwardAuthStatus>(`/servers/${encodeURIComponent(serverId)}/forward-auth/deploy`, {
			method: "POST",
			body: JSON.stringify(body),
		}),

	/** Removes the auth service: every domain it protected on the server is open to everyone from then on. */
	removeForwardAuth: (serverId: string) =>
		apiFetch<ForwardAuthStatus>(`/servers/${encodeURIComponent(serverId)}/forward-auth`, {
			method: "DELETE",
			body: JSON.stringify({ confirm: true }),
		}),

	/** Writes every route of the server again from the database, as a job (PRX-020). */
	reconcile: (serverId: string) =>
		apiFetch<{ job_id: string; status: string; server_id: string | null }>(
			`/servers/${encodeURIComponent(serverId)}/proxy/reconcile`,
			{ method: "POST" },
		),

	/** The HTTP routers and services a Traefik on the server holds (PRX-021). */
	discovery: (serverId: string) =>
		apiFetch<Schema<"DiscoveryResponse">>(`/servers/${encodeURIComponent(serverId)}/proxy/discovery`),

	/** Makes each chosen discovered router a domain of an application or a compose (PRX-021). */
	importRouters: (serverId: string, body: Schema<"ImportRoutersRequest">) =>
		apiFetch<ImportRoutersResult>(`/servers/${encodeURIComponent(serverId)}/proxy/discovery/import`, {
			method: "POST",
			body: JSON.stringify(body),
		}),

	/** The wildcard domain a server generates its default URLs under (DOM-013). */
	wildcardDomain: (serverId: string) =>
		apiFetch<Schema<"WildcardDomain">>(`/servers/${encodeURIComponent(serverId)}/wildcard-domain`),

	/** Sets or clears the wildcard domain of a server; empty goes back to the default (DOM-013). */
	setWildcardDomain: (serverId: string, wildcardDomain: string | null) =>
		apiFetch<Schema<"WildcardDomain">>(`/servers/${encodeURIComponent(serverId)}/wildcard-domain`, {
			method: "PUT",
			body: JSON.stringify({ wildcard_domain: wildcardDomain }),
		}),

	/** The snapshots of `acme.json`, newest first (DOM-011). */
	acmeSnapshots: async (serverId: string) =>
		(await apiFetch<{ snapshots: AcmeSnapshot[] }>(`/servers/${encodeURIComponent(serverId)}/proxy/acme/snapshots`)).snapshots,

	/** Snapshots the current `acme.json` now (DOM-011). */
	createAcmeSnapshot: (serverId: string) =>
		apiFetch<{ server_id: string | null; snapshot: AcmeSnapshot }>(
			`/servers/${encodeURIComponent(serverId)}/proxy/acme/snapshots`,
			{ method: "POST" },
		),

	/** Restores a snapshot over `acme.json` and restarts Traefik; the current file is snapshotted first (DOM-011). */
	restoreAcmeSnapshot: (serverId: string, name: string) =>
		apiFetch<Record<string, unknown>>(
			`/servers/${encodeURIComponent(serverId)}/proxy/acme/snapshots/${encodeURIComponent(name)}/restore`,
			{ method: "POST", body: JSON.stringify({ confirm: true }) },
		),

	/** Deletes one snapshot (DOM-011). */
	deleteAcmeSnapshot: (serverId: string, name: string) =>
		apiFetch<{ ok: boolean; deleted: string }>(
			`/servers/${encodeURIComponent(serverId)}/proxy/acme/snapshots/${encodeURIComponent(name)}`,
			{ method: "DELETE", body: JSON.stringify({ confirm: true }) },
		),

	/** Runs the certificate-expiry check now, across all servers (DOM-012). */
	checkCertificateExpiry: () =>
		apiFetch<CertificateExpiryReport>("/settings/certificates/check-expiry", { method: "POST" }),
};

// ── Networks (servers-monitoring task 12) ──────────────────────────────

export interface Network {
	id: string;
	name: string;
	driver: string;
	internal: boolean;
	attachable: boolean;
	organization_id: string;
	server_id: string | null;
	created_at: string;
}

// Backend wire format for network responses (routers/network.rs
// NetworkResponse) — `network_id` instead of the UI-facing `id`.
interface NetworkWire {
	network_id: string;
	name: string;
	docker_id: string | null;
	driver: string;
	internal: boolean;
	attachable: boolean;
	server_id: string | null;
	organization_id: string;
	created_at: string;
}

const mapNetwork = (n: NetworkWire): Network => ({
	id: n.network_id,
	name: n.name,
	driver: n.driver,
	internal: n.internal,
	attachable: n.attachable,
	organization_id: n.organization_id,
	server_id: n.server_id,
	created_at: n.created_at,
});

export const networksApi = {
	list: async (): Promise<Network[]> => {
		const wire = await apiFetchList<NetworkWire>("/networks");
		return wire.map(mapNetwork);
	},

	create: async (body: {
		name: string;
		driver: string;
		internal?: boolean;
		attachable?: boolean;
		organization_id: string;
		server_id?: string;
	}): Promise<Network> =>
		mapNetwork(
			await apiFetch<NetworkWire>("/networks", {
				method: "POST",
				body: JSON.stringify(body),
			}),
		),

	sync: () =>
		apiFetch<{ synced: number; recreated: number; pruned: number }>("/networks/sync", {
			method: "POST",
		}),

	resync: () =>
		apiFetch<{ synced: number; recreated: number; pruned: number }>("/networks/resync", {
			method: "POST",
		}),

	import: async (name: string): Promise<Network> =>
		mapNetwork(
			await apiFetch<NetworkWire>(`/networks/import/${encodeURIComponent(name)}`, {
				method: "POST",
			}),
		),

	inspect: (id: string) => apiFetch<Record<string, unknown>>(`/networks/${id}`),

	remove: (id: string) => apiFetchRaw(`/networks/${id}`, { method: "DELETE" }),
};

// ── Swarm ────────────────────────────────────────────────────────────

export type SwarmService = Schema<"SwarmServiceSummary">;

export type SwarmNode = Schema<"SwarmNodeSummary">;

export const swarmApi = {
	listServices: () => apiFetchList<SwarmService>("/swarm/services"),

	listNodes: () => apiFetchList<SwarmNode>("/swarm/nodes"),
};

// ── Tags ──────────────────────────────────────────────────────────────

export type Tag = Schema<"TagResponse">;

export const tagsApi = {
	list: () => apiFetchList<Tag>("/tags"),

	// J-5: BE CreateTagRequest (routers/tag.rs:58) requires organization_id —
	// without it the POST 422s. Same "default" org pattern as the other
	// settings creates.
	create: (body: { name: string; color?: string; organization_id: string }) =>
		apiFetch<Tag>("/tags", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	delete: (id: string) => apiFetchRaw(`/tags/${id}`, { method: "DELETE" }),

	/** Assign a tag to many projects at once (proxy-domains task 10). */
	bulkAssign: (id: string, projectIds: string[]) =>
		apiFetch<{ assigned: string[]; failed: string[] }>(`/tags/${id}/bulk-assign`, {
			method: "POST",
			body: JSON.stringify({ project_ids: projectIds }),
		}),
};

// ── Destinations ──────────────────────────────────────────────────────

export type Destination = Schema<"DestinationResponse">;

export const destinationsApi = {
	list: () => apiFetchList<Destination>("/destinations"),

	// J-14: BE CreateDestinationRequest (routers/destination.rs:65) requires
	// access_key/secret_access_key/bucket/region/endpoint/organization_id —
	// it has no `type` field and no `secret_key` alias.
	create: (body: {
		name: string;
		access_key: string;
		secret_access_key: string;
		bucket: string;
		region: string;
		endpoint: string;
		organization_id: string;
	}) =>
		apiFetch<Destination>("/destinations", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	delete: (id: string) => apiFetchRaw(`/destinations/${id}`, { method: "DELETE" }),
};

// ── Database Services ───────────────────────────────────────────────────

export interface DatabaseService {
	id: string;
	name: string;
	app_name: string;
	description: string | null;
	docker_image: string;
	application_status: string;
	external_port: number | null;
	environment_id: string;
	server_id: string | null;
	created_at: string;
	/** The engine's own configuration file; left out where the engine has none. */
	config?: string | null;
	/** Run by the image on the first start alone; left out where it runs none. */
	init_scripts?: DatabaseInitScript[] | null;
}

/** One init script of a database: a file in the engine's init directory. */
export interface DatabaseInitScript {
	filename: string;
	content: string;
}

export type DatabaseServiceType = "postgres" | "mysql" | "mariadb" | "mongo" | "redis" | "libsql";

interface CreateDatabaseBody {
	name: string;
	app_name?: string;
	environment_id: string;
	description?: string;
	docker_image?: string;
	database_name?: string;
	database_user?: string;
	database_password?: string;
	database_root_password?: string;
}

/** The body of `POST /{engine}/{id}/update`. Each engine takes the fields its row has room for. */
export interface UpdateDatabaseBody {
	name?: string;
	database_name?: string;
	database_user?: string;
	docker_image?: string;
	description?: string;
	command?: string;
	args?: string[];
	config?: string;
	init_scripts?: DatabaseInitScript[];
	enable_ssl?: boolean;
	ssl_mode?: string;
	memory_reservation?: string;
	memory_limit?: string;
	cpu_reservation?: string;
	cpu_limit?: string;
	redeploy?: boolean;
}

/** The answer of `GET /{engine}/{id}/connection`: the URLs of the database and where its CA is downloaded from. */
export interface DatabaseConnection {
	engine: string;
	enable_ssl: boolean;
	ssl_mode: string;
	internal_url: string | null;
	external_url: string | null;
	/** The password in the URLs is a mask: the caller may not read secrets. */
	masked: boolean;
	ca: { url: string; file: string; certificate: string } | null;
	certificate: {
		common_name: string;
		subject_alternative_names: string[];
		valid_until: string;
		issued_at: string;
	} | null;
}

/** A dump uploaded to an import, or the object of a destination it is read from. */
export type DatabaseImportSource =
	| { kind: "upload"; file: File; overwrite: boolean }
	| { kind: "s3"; destination_id: string; s3_key: string; overwrite: boolean };

/** What `POST …/import` answers: the job it queued and the deployment whose log it writes. */
export interface QueuedImport {
	job_id: string;
	deploymentId: string;
	status: string;
}

/** The options of an import request: the multipart body of an upload, which names its own content type, or the JSON that names an S3 object. */
function importOptions(source: DatabaseImportSource): RequestInit {
	if (source.kind === "upload") {
		const form = new FormData();
		form.append("file", source.file);
		form.append("overwrite", String(source.overwrite));
		return { body: form, headers: {} };
	}
	return {
		body: JSON.stringify({
			destination_id: source.destination_id,
			s3_key: source.s3_key,
			overwrite: source.overwrite,
		}),
	};
}

/** What a user may do in one logical database. Each level holds the ones below it. */
export type Privilege = "read" | "write" | "ddl" | "all";

/** What makes a query one of the top. */
export type QueryStatsOrder = "total_time" | "calls" | "mean_time" | "rows";

function createDatabaseApi(prefix: string) {
	return {
		list: () => apiFetchList<DatabaseService>(`/${prefix}`),

		listByEnv: (envId: string) =>
			apiFetchList<DatabaseService>(`/${prefix}?environment_id=${envId}`),

		get: (id: string) => apiFetch<DatabaseService>(`/${prefix}/${id}`),

		// Backend Create{Engine}Request requires app_name — derive it the way
		// upstream dokploy does (cleanAppName: lowercase, spaces -> hyphens)
		// when the caller didn't provide one.
		create: (body: CreateDatabaseBody) =>
			apiFetch<DatabaseService>(`/${prefix}`, {
				method: "POST",
				body: JSON.stringify({
					...body,
					app_name: body.app_name ?? cleanAppName(body.name),
				}),
			}),

		delete: (id: string) =>
			apiFetchRaw(`/${prefix}/${id}`, { method: "DELETE" }),

		deploy: (id: string) =>
			apiFetch<{ ok: boolean }>(`/${prefix}/${id}/deploy`, { method: "POST" }),

		stop: (id: string) =>
			apiFetch<{ ok: boolean }>(`/${prefix}/${id}/stop`, { method: "POST" }),

		start: (id: string) =>
			apiFetch<{ ok: boolean }>(`/${prefix}/${id}/start`, { method: "POST" }),

		saveEnvironment: (id: string, env: string | null) =>
			apiFetch<{ ok: boolean }>(`/${prefix}/${id}/save-environment`, {
				method: "POST",
				body: JSON.stringify({ env }),
			}),

		saveConnection: (id: string, external_port: number | null) =>
			apiFetch<{ ok: boolean }>(`/${prefix}/${id}/save-connection`, {
				method: "POST",
				body: JSON.stringify({ external_port }),
			}),

		// databases-backups task 8 — logs with tail/since/search. NOTE: every
		// engine returns ONE joined string (json!({"logs": logs.join("")}));
		// split on newlines client-side after fetch.
		logs: (id: string, params?: { tail?: number; since?: number; search?: string }) => {
			const qs = new URLSearchParams();
			if (params?.tail !== undefined) qs.set("tail", String(params.tail));
			if (params?.since !== undefined) qs.set("since", String(params.since));
			if (params?.search) qs.set("search", params.search);
			const query = qs.toString();
			return apiFetch<{ logs: string }>(`/${prefix}/${id}/logs${query ? `?${query}` : ""}`);
		},

		// databases-backups task 7 — advanced settings update + rebuild
		update: (id: string, body: {
			database_name?: string;
			database_user?: string;
			docker_image?: string;
			description?: string;
			command?: string;
			args?: string[];
			config?: string;
			init_scripts?: DatabaseInitScript[];
			memory_reservation?: string;
			memory_limit?: string;
			cpu_limit?: number;
			external_port?: number | null;
		}) =>
			apiFetch<DatabaseService>(`/${prefix}/${id}/update`, {
				method: "POST",
				body: JSON.stringify(body),
			}),

		rebuild: (id: string) =>
			apiFetch<{ ok: boolean }>(`/${prefix}/${id}/rebuild`, { method: "POST" }),

		// Removes every key. The API refuses a flush the request does not confirm.
		flush: (id: string) =>
			apiFetch<{ ok: boolean }>(`/${prefix}/${id}/flush`, {
				method: "POST",
				body: JSON.stringify({ confirm_flush: true }),
			}),

		// The one page of a database (P17.S05), typed by the document.
		detail: (id: string) => apiFetch<Schema<"DatabaseResponse">>(`/${prefix}/${id}`),

		save: (id: string, body: UpdateDatabaseBody) =>
			apiFetch<Schema<"DatabaseResponse">>(`/${prefix}/${id}/update`, {
				method: "POST",
				body: JSON.stringify(body),
			}),

		connection: (id: string) => apiFetch<DatabaseConnection>(`/${prefix}/${id}/connection`),

		changePassword: (id: string, new_password: string) =>
			apiFetch<{ ok: boolean }>(`/${prefix}/${id}/change-password`, {
				method: "POST",
				body: JSON.stringify({ new_password }),
			}),

		logicalDatabases: (id: string) => apiFetchList<Schema<"LogicalDatabase">>(`/${prefix}/${id}/databases`),

		createLogicalDatabase: (id: string, name: string) =>
			apiFetch<Schema<"LogicalDatabase">>(`/${prefix}/${id}/databases`, {
				method: "POST",
				body: JSON.stringify({ name }),
			}),

		// A drop cannot be undone, so the request says it means it.
		dropLogicalDatabase: (id: string, name: string) =>
			apiFetch<{ ok: boolean }>(`/${prefix}/${id}/databases/${name}/drop`, {
				method: "POST",
				body: JSON.stringify({ confirm_drop: true }),
			}),

		users: (id: string) => apiFetchList<Schema<"LogicalUser">>(`/${prefix}/${id}/users`),

		createUser: (
			id: string,
			body: { username: string; password: string; database?: string; privileges: Privilege[] },
		) =>
			apiFetch<Schema<"LogicalUser">>(`/${prefix}/${id}/users`, {
				method: "POST",
				body: JSON.stringify(body),
			}),

		grant: (id: string, name: string, body: { database: string; privileges: Privilege[] }) =>
			apiFetch<{ ok: boolean }>(`/${prefix}/${id}/users/${name}/privileges`, {
				method: "POST",
				body: JSON.stringify(body),
			}),

		dropUser: (id: string, name: string) =>
			apiFetch<{ ok: boolean }>(`/${prefix}/${id}/users/${name}/drop`, {
				method: "POST",
				body: JSON.stringify({ confirm_drop: true }),
			}),

		queryStats: (id: string, params: { limit?: number; order?: QueryStatsOrder }) => {
			const qs = new URLSearchParams();
			if (params.limit !== undefined) qs.set("limit", String(params.limit));
			if (params.order) qs.set("order", params.order);
			const query = qs.toString();
			return apiFetch<Schema<"QueryStats">>(`/${prefix}/${id}/query-stats${query ? `?${query}` : ""}`);
		},

		// Queues the import of a dump, into the database of the row or into the logical
		// database `database` where the engine has them (P07.S07).
		importDump: (id: string, source: DatabaseImportSource) =>
			apiFetch<QueuedImport>(`/${prefix}/${id}/import`, { method: "POST", ...importOptions(source) }),

		importInto: (id: string, database: string, source: DatabaseImportSource) =>
			apiFetch<QueuedImport>(
				`/${prefix}/${id}/databases/${database}/import`,
				{ method: "POST", ...importOptions(source) },
			),
	};
}

/** Every engine's client, by the slug `GET /database-engines` gives it, made once. */
const engineApis = new Map<string, ReturnType<typeof createDatabaseApi>>();

/** The client of the engine `engine`: the same routes under `/{engine}`, whichever engine it is. */
export function databaseApi(engine: string): ReturnType<typeof createDatabaseApi> {
	let api = engineApis.get(engine);
	if (!api) {
		api = createDatabaseApi(engine);
		engineApis.set(engine, api);
	}
	return api;
}

export const postgresApi = createDatabaseApi("postgres");
export const mysqlApi = createDatabaseApi("mysql");
export const mariadbApi = createDatabaseApi("mariadb");
export const mongoApi = createDatabaseApi("mongo");
export const redisApi = createDatabaseApi("redis");
export const libsqlApi = createDatabaseApi("libsql");

/** What the one page of a database needs to know about its engine. */
export type EngineDescription = Schema<"EngineDescription">;

export const enginesApi = {
	/** Every engine the panel serves, in the order it lists them. */
	list: () => apiFetchList<EngineDescription>("/database-engines"),
};

export const databaseApis: Record<DatabaseServiceType, ReturnType<typeof createDatabaseApi>> = {
	postgres: postgresApi,
	mysql: mysqlApi,
	mariadb: mariadbApi,
	mongo: mongoApi,
	redis: redisApi,
	libsql: libsqlApi,
};

// ── Domains ────────────────────────────────────────────────────────────

/** The DNS pre-check of a host against the server it is deployed on (`DnsCheck`, `core/crates/oxploy-domain/src/dns_check.rs`). */
export interface DnsCheck {
	host: string;
	/** `points_to_server`, `points_elsewhere`, `no_record`, `lookup_failed` or `skipped`. */
	status: string;
	resolved: string[];
	expected: string[];
	cdn: string | null;
	message: string;
	/** `message` again when the result is a warning, else `null`. */
	warning: string | null;
}

/** What became of the DNS record of a host at a DNS provider whose zone covers it (`ManagedDns`, `core/crates/oxploy-domain/src/managed_dns.rs`). */
export interface ManagedDns {
	host: string;
	/** `created`, `updated`, `adopted`, `referenced`, `conflict`, `deleted`, `already_gone`, `changed_externally`, `not_owned`, `in_use`, `failed` or `skipped`. */
	status: string;
	message: string;
	provider: string | null;
	zone: string | null;
	record_type: string | null;
	content: string | null;
	/** Whether Oxploy created the record. */
	owned: boolean | null;
}

export interface Domain {
	id: string;
	host: string;
	path: string | null;
	port: number;
	https: boolean;
	certificate_type: string | null;
	/** The uploaded certificate the domain is served with, when its type is custom (PRX-023). */
	certificate_id?: string | null;
	/** Whether the domain routes at all; a disabled one answers 404 (DOM-007). */
	enabled: boolean;
	/** Whether every other domain of its owner redirects to this one (DOM-018). */
	is_primary: boolean;
	application_id: string | null;
	compose_id: string | null;
	created_at: string;
	/** Answered by a create, an update and a toggle alone: `null` when the proxy of the server asks for no certificate. */
	dns_check?: DnsCheck | null;
	/** Answered by a create, by an update that changes the host and by a delete: `null` when no zone covers the host. */
	managed_dns?: ManagedDns | null;
}

export const domainsApi = {
	list: () => apiFetchList<Domain>("/domains"),

	listByApp: (appId: string) =>
		apiFetchList<Domain>(`/domains?application_id=${appId}`),

	listByCompose: (composeId: string) =>
		apiFetchList<Domain>(`/domains?compose_id=${composeId}`),

	create: (body: { host: string; path?: string; port: number; https?: boolean; certificate_type?: string; certificate_id?: string; application_id?: string; compose_id?: string; forward_auth_enabled?: boolean }) =>
		apiFetch<Domain>("/domains", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	/** Switches a domain on or off and applies it to the live proxy (DOM-007); a disabled domain answers 404. */
	toggle: (id: string) => apiFetch<Domain>(`/domains/${id}/toggle`, { method: "POST" }),

	/** Makes a domain the primary one of its owner, to which the others redirect (DOM-018). A disabled domain is refused. */
	setPrimary: (id: string) => apiFetch<Domain>(`/domains/${id}/primary`, { method: "POST" }),

	/** Stops a domain being the primary one (DOM-018). */
	unsetPrimary: (id: string) => apiFetch<Domain>(`/domains/${id}/primary`, { method: "DELETE" }),

	/** Where the user signs in to the DNS provider and approves the record of a domain's host. */
	domainConnect: (id: string) => apiFetch<DomainConnect>(`/domains/${id}/domain-connect`),

	delete: (id: string) =>
		apiFetchRaw(`/domains/${id}`, { method: "DELETE" }),
};

// ── Cluster ───────────────────────────────────────────────────────────

export const clusterApi = {
	status: () => apiFetch<Schema<"ClusterStatusResponse">>("/cluster/status"),

	join: (body: { remote_address: string; remote_port?: number; join_token: string }) =>
		apiFetch<void>("/cluster/join", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	leave: () => apiFetch<void>("/cluster/leave", { method: "POST" }),

	// J-28: BE route is DELETE /cluster/nodes/{node_id}
	// (routers/mod.rs:670 → cluster::remove_node). The old
	// DELETE /cluster/nodes/{id}/leave route never existed.
	removeNode: (nodeId: string) =>
		apiFetch<void>(`/cluster/nodes/${nodeId}`, { method: "DELETE" }),
};

// ── AI ────────────────────────────────────────────────────────────────

// J-13: aligned to BE AiResponse (routers/ai.rs:18) — the wire carries
// api_url/model/is_enabled; there is no provider_type or api_key in
// responses.
export interface AiProvider {
	id: string;
	name: string;
	api_url: string;
	model: string;
	is_enabled: boolean;
}

export const aiApi = {
	list: () => apiFetchList<AiProvider>("/ai"),

	// J-13: BE CreateAiRequest (routers/ai.rs:62) requires api_url (min 1),
	// api_key, model and organization_id; it has no provider_type field.
	create: (body: {
		name: string;
		api_url: string;
		api_key: string;
		model: string;
		is_enabled?: boolean;
		organization_id: string;
	}) =>
		apiFetch<AiProvider>("/ai", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	/** Ask the configured provider to analyze logs (raw text preferred,
	 * else a deploymentId whose log file is read server-side). */
	analyzeLogs: (body: { logs?: string; deployment_id?: string; log_type?: string }) =>
		apiFetch<{ summary: string }>("/ai/analyze-logs", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	delete: (id: string) => apiFetchRaw(`/ai/${id}`, { method: "DELETE" }),

	// proxy-domains task 11 — model list + connection test per provider
	models: (aiId: string) =>
		apiFetch<{ models: string[] }>(`/ai/models?ai_id=${encodeURIComponent(aiId)}`),

	testConnection: (aiId: string) =>
		apiFetch<{ ok: boolean }>(`/ai/test-connection?ai_id=${encodeURIComponent(aiId)}`),
};

// ── Mounts ──────────────────────────────────────────────────────────

export type Mount = Schema<"MountResponse">;

export const mountsApi = {
	list: (applicationId: string) =>
		apiFetchList<Mount>(`/mounts?application_id=${applicationId}`),

	// J-12: BE CreateMountRequest (routers/mount.rs:110) requires
	// service_type; unknown values silently default to "application".
	create: (body: {
		application_id: string;
		mount_type: string;
		service_type: string;
		mount_path: string;
		host_path?: string;
		volume_name?: string;
		file_path?: string;
		content?: string;
		compose_id?: string;
	}) =>
		apiFetch<Mount>("/mounts", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/mounts/${id}`, { method: "DELETE" }),
};

// ── Ports ───────────────────────────────────────────────────────────

export type Port = Schema<"PortResponse">;

export const portsApi = {
	list: (applicationId: string) =>
		apiFetchList<Port>(`/ports?application_id=${applicationId}`),

	// J-10: BE CreatePortRequest (routers/port.rs:101) requires
	// published_port/target_port (1..65535).
	create: (body: {
		application_id: string;
		published_port: number;
		target_port: number;
		protocol?: string;
		publish_mode?: string;
	}) =>
		apiFetch<Port>("/ports", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/ports/${id}`, { method: "DELETE" }),
};

// ── Security ────────────────────────────────────────────────────────

export type SecurityRule = Schema<"SecurityResponse">;

export const securityApi = {
	list: (applicationId: string) =>
		apiFetchList<SecurityRule>(`/security?application_id=${applicationId}`),

	// J-11: BE CreateSecurityRequest (routers/security.rs:101) requires
	// username + password + application_id.
	create: (body: { application_id: string; username: string; password: string }) =>
		apiFetch<SecurityRule>("/security", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/security/${id}`, { method: "DELETE" }),
};

// ── Server Settings ───────────────────────────────────────────────────

// ── Proxy operations (P09.S02) ────────────────────────────────────────

/** What version the proxy of a server runs (`GET /servers/{id}/proxy/version`). */
export interface ProxyVersion {
	container: { name: string; state: string; started_at: string | null; restart_count: number } | null;
	image: string | null;
	current_version: string | null;
	recommended_version: string | null;
	// `not_found`, `custom`, `unknown`, `outdated`, `up_to_date` or `newer`.
	version_status: string;
	error: string | null;
}

/** The routers and services the proxy holds (`GET /servers/{id}/proxy/overview`). */
export interface ProxyOverview {
	container: { name: string; state: string; started_at: string | null; restart_count: number };
	image: string | null;
	version: string | null;
	summary: Record<string, number>;
	routers: {
		name: string;
		rule: string;
		entry_points: string[];
		service: string | null;
		middlewares: string[];
		provider: string | null;
		status: string;
	}[];
	services: {
		name: string;
		kind: string | null;
		status: string;
		used_by: string[];
		servers: number;
	}[];
}

/** Whether the panel's port is published (`GET /settings/panel-port`). */
export interface PanelPort {
	enabled: boolean;
	port: number | null;
	container_port: number;
	panel_host: string | null;
	accessed_via_panel_host: boolean;
	reopen_port: number;
	recovery_command: string | null;
	error: string | null;
}

/** Where the panel answers (`PanelDomain` of `routers/panel_domain.rs`, P17.S27), which the document types only as an object. */
export interface PanelDomain {
	host: string | null;
	https: boolean;
	addresses: string[];
	nip_io: string | null;
	proxy_type: string;
	certificate_type: string;
	certificate_id: string | null;
	error: string | null;
	managed_dns: ManagedDns | null;
}

/** Mirrors the backend SettingsResponse (GET/PATCH /settings). */
export interface ServerSettings {
	server_ip: string | null;
	host: string | null;
	https: boolean;
	lets_encrypt_email: string | null;
	enable_docker_cleanup: boolean;
	traefik_dashboard: boolean | null;
	/** An IANA name, read by cron and by the display; `UTC` until one is saved (PLT-019). */
	instance_timezone: string;
	/** Lets a custom run option be privileged, as `--privileged` or `--device` is (RUN-026). */
	allow_privileged_container_options: boolean;
	/** Restarts a resource may make on its own before the poller stops it; `0` never stops it (RUN-033). */
	max_restart_count: number;
	/** The largest archive an application upload accepts, in MiB (SRC-006). */
	max_upload_size_mb: number;
	/** How many rollback snapshots each application keeps (APP-008). */
	rollback_retention_count: number;
	/** Nothing deploys to the host the panel itself runs on (SRV-024). */
	remote_servers_only: boolean;
	/** Whether anyone may make an account; invitations still work when not (IAM-026). */
	is_registration_enabled: boolean;
	is_passkey_enabled: boolean;
	/** The addresses API tokens may be used from; empty is every address (IAM-029). */
	api_allowed_ips: string[];
	/** Answered by PATCH /settings alone: why the proxy could not be made to route the panel as stored. */
	error?: string;
}

/** The fields of `PATCH /settings` the Instance page writes (PLT-019, RUN-026, RUN-033, SRV-024, APP-008, SRC-006). */
export type InstanceSettings = Pick<
	ServerSettings,
	| "instance_timezone"
	| "allow_privileged_container_options"
	| "max_restart_count"
	| "max_upload_size_mb"
	| "rollback_retention_count"
	| "remote_servers_only"
>;

export const serverSettingsApi = {
	get: () => apiFetch<ServerSettings>("/settings"),

	update: (body: Partial<ServerSettings>) =>
		apiFetch<ServerSettings>("/settings", {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	// NOTE: backend route is /settings/traefik-config (GET + POST, mod.rs) —
	// the static traefik.yml lives here, NOT under /settings/traefik/file.
	getTraefikConfig: () => apiFetch<{ config: string }>("/settings/traefik-config"),

	updateTraefikConfig: (config: string) =>
		apiFetch<{ config: string }>("/settings/traefik-config", {
			method: "POST",
			body: JSON.stringify({ config }),
		}),

	reloadTraefik: () =>
		apiFetch<{ ok: boolean }>("/settings/reload-traefik", {
			method: "POST",
		}),

	// The proxy this host routes through (P09.S01): `none` comes with a
	// warning, since nothing on this page is read by a proxy of ours then.
	getLocalProxy: () =>
		apiFetch<{ proxy_type: string; warning: string | null }>("/servers/local/proxy"),

	// Proxy operations (P09.S02). The upgrade is a queued job: the response
	// names it, and the task history says how it ended.
	getProxyVersion: (serverId = "local") =>
		apiFetch<ProxyVersion>(`/servers/${encodeURIComponent(serverId)}/proxy/version`),

	upgradeProxy: (serverId: string, body: { version?: string; confirm: boolean }) =>
		apiFetch<{ job_id: string; status: string; version: string }>(
			`/servers/${encodeURIComponent(serverId)}/proxy/upgrade`,
			{
				method: "POST",
				body: JSON.stringify(body),
			},
		),

	getProxyOverview: (serverId = "local") =>
		apiFetch<ProxyOverview>(`/servers/${encodeURIComponent(serverId)}/proxy/overview`),

	// Run the daily check of the proxy versions now.
	checkProxyVersions: () =>
		apiFetch<{ checked: number; outdated: number }>("/settings/proxy-version/check", {
			method: "POST",
		}),

	getPanelPort: () => apiFetch<PanelPort>("/settings/panel-port"),

	/** Where the panel answers (P17.S27): its domain, every address it was reached at, its nip.io name and the certificate it is served with. */
	getPanelDomain: () => apiFetch<PanelDomain>("/settings/panel-domain"),

	/** Moves the panel to a domain, with its certificate type, the uploaded certificate Caddy serves and whether to make the DNS record. */
	setPanelDomain: (body: {
		host: string;
		https?: boolean;
		certificate_type?: string;
		certificate_id?: string;
		create_dns_record?: boolean;
	}) =>
		apiFetch<PanelDomain>("/settings/panel-domain", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	/** Stops answering at one old address of the panel; its own domain cannot be removed, only moved from. */
	removePanelAddress: (host: string) =>
		apiFetch<PanelDomain>(`/settings/panel-domain/${encodeURIComponent(host)}`, { method: "DELETE" }),

	// Closing the port is refused unless the request came in through the
	// panel's domain: the 422 says so, and the switch shows it.
	setPanelPort: (enabled: boolean) =>
		apiFetch<{ enabled: boolean; port: number | null; changed: boolean; message: string }>(
			"/settings/panel-port",
			{
				method: "POST",
				body: JSON.stringify({ enabled }),
			},
		),

	// ── batch C (round 32) ────────────────────────────────────────────────
	// Web-domain panel (task 9): PATCH /settings accepts host/https/
	// lets_encrypt_email/server_ip.
	updateWebDomain: (body: {
		host?: string;
		https?: boolean;
		lets_encrypt_email?: string;
		server_ip?: string;
	}) =>
		apiFetch<ServerSettings>("/settings", {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	// Requests activation + log cleanup (task 7)
	// NOTE: backend returns AccessLogSwitch (settings.rs have_activate_requests).
	requestsActive: () => apiFetch<AccessLogSwitch>("/settings/requests/active"),

	toggleRequests: (enabled: boolean) =>
		apiFetch<AccessLogSwitch>("/settings/requests/toggle", {
			method: "POST",
			body: JSON.stringify({ enabled }),
		}),

	/** Cancel every deployment job still queued, on every server. One a worker is running is left alone. */
	cleanDeploymentQueue: () =>
		apiFetch<CleanDeploymentQueueResult>("/settings/clean-deployment-queue", { method: "POST" }),

	getLogCleanup: () =>
		apiFetch<{ active: boolean; cron: string }>("/settings/log-cleanup"),

	updateLogCleanup: (cronExpression: string) =>
		apiFetch<{ active: boolean; cron: string }>("/settings/log-cleanup", {
			method: "POST",
			body: JSON.stringify({ cron_expression: cronExpression }),
		}),

	// Web-server ops (task 17)
	getTraefikEnv: () =>
		apiFetch<{ env: string[] }>("/settings/traefik-env"),

	updateTraefikEnv: (env: Record<string, string>) =>
		apiFetch<{ ok: boolean }>("/settings/traefik-env", {
			method: "POST",
			body: JSON.stringify({ env }),
		}),

	getTraefikPorts: () =>
		apiFetch<{ ports: number[] }>("/settings/traefik-ports"),

	updateTraefikPorts: (ports: number[]) =>
		apiFetch<{ ports: number[] }>("/settings/traefik-ports", {
			method: "POST",
			body: JSON.stringify({ ports }),
		}),

	toggleDashboard: (enabled: boolean) =>
		apiFetch<{ ok: boolean }>("/settings/toggle-dashboard", {
			method: "POST",
			body: JSON.stringify({ enabled }),
		}),

	// Storage cleanup (task 16)
	cleanUnusedImages: () =>
		apiFetch<Record<string, unknown>>("/settings/clean-unused-images", { method: "POST" }),

	cleanUnusedVolumes: () =>
		apiFetch<Record<string, unknown>>("/settings/clean-unused-volumes", { method: "POST" }),

	cleanDockerBuilder: () =>
		apiFetch<Record<string, unknown>>("/settings/clean-docker-builder", { method: "POST" }),

	cleanDockerPrune: () =>
		apiFetch<Record<string, unknown>>("/settings/clean-docker-prune", { method: "POST" }),

	updateDockerCleanup: (enabled: boolean) =>
		apiFetch<{ ok: boolean }>("/settings/update-docker-cleanup", {
			method: "POST",
			body: JSON.stringify({ enabled }),
		}),

	// Traefik dynamic-config file manager (plan task 8). NOTE: no DELETE
	// route exists server-side — remove is not offered.
	listTraefikFiles: () =>
		apiFetch<{ files: { name: string; is_directory: boolean }[] }>("/settings/traefik-directories"),

	readTraefikFile: (path: string) =>
		apiFetch<{ config: string }>(`/settings/traefik-file?path=${encodeURIComponent(path)}`),

	deleteTraefikFile: (path: string) =>
		apiFetch<{ status: string }>(`/settings/traefik-file?path=${encodeURIComponent(path)}`, {
			method: "DELETE",
		}),

	writeTraefikFile: (path: string, content: string) =>
		apiFetch<{ ok: boolean }>("/settings/traefik-file", {
			method: "POST",
			body: JSON.stringify({ path, content }),
		}),

	// Global builds concurrency (servers-monitoring task 6). GET added in
	// backend-gaps round 28 — same shape as the setter response.
	getBuildsConcurrency: () =>
		apiFetch<{ buildsConcurrency: number }>("/settings/builds-concurrency"),

	updateBuildsConcurrency: (buildsConcurrency: number) =>
		apiFetch<{ buildsConcurrency: number }>("/settings/builds-concurrency", {
			method: "POST",
			body: JSON.stringify({ builds_concurrency: buildsConcurrency }),
		}),
};

// ── Instance settings (IAM-026, IAM-029, PLT-017) ─────────────────────

export const instanceSettingsApi = {
	/** The version the panel runs (`GET /settings/version`). */
	version: () => apiFetch<{ version: string }>("/settings/version"),

	settings: () => serverSettingsApi.get(),

	/** Saves the fields it is given; the others keep their values. */
	saveSettings: (body: InstanceSettings) =>
		apiFetch<ServerSettings>("/settings", {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	registration: () => apiFetch<{ enabled: boolean }>("/settings/registration"),

	setRegistration: (enabled: boolean) =>
		apiFetch<{ enabled: boolean }>("/settings/registration", {
			method: "PUT",
			body: JSON.stringify({ enabled }),
		}),

	/** Whether MCP clients may call a tool that writes (`GET` and `PUT /settings/mcp`). */
	mcpWrites: () => apiFetch<{ is_mcp_write_enabled: boolean }>("/settings/mcp"),

	setMcpWrites: (enabled: boolean) =>
		apiFetch<{ is_mcp_write_enabled: boolean }>("/settings/mcp", {
			method: "PUT",
			body: JSON.stringify({ enabled }),
		}),

	apiIpAllowlist: () => apiFetch<{ allowed_ips: string[] }>("/settings/api-ip-allowlist"),

	setApiIpAllowlist: (allowedIps: string[]) =>
		apiFetch<{ allowed_ips: string[] }>("/settings/api-ip-allowlist", {
			method: "PUT",
			body: JSON.stringify({ allowed_ips: allowedIps }),
		}),

	/** How many build jobs may wait per server, as the default of every server (JOB-005). */
	deploymentQueueLimit: () =>
		apiFetch<{ deployment_queue_limit: number }>("/settings/deployment-queue-limit"),

	setDeploymentQueueLimit: (limit: number) =>
		apiFetch<{ deployment_queue_limit: number }>("/settings/deployment-queue-limit", {
			method: "POST",
			body: JSON.stringify({ deployment_queue_limit: limit }),
		}),
};

// ── The update of the panel (PLT-003, PLT-004, PLT-020) ───────────────

/** What a check for a newer release found (`POST /settings/update-data`). */
export type UpdateData = Schema<"UpdateData">;

/** What starting an update answered: it goes on in a container of its own (`POST /settings/update-server`). */
export type UpdateStarted = Schema<"UpdateStarted">;

/** What became of the update the data dir keeps, and whether its container is up (`GET /settings/update-status`). */
export type UpdateStatus = Schema<"UpdateStatusResponse">;

export const updateApi = {
	check: () => apiFetch<UpdateData>("/settings/update-data", { method: "POST" }),

	/** Starts the update. Without an image it is the latest release, which must be newer than the one running. */
	start: (image?: string) =>
		apiFetch<UpdateStarted>("/settings/update-server", {
			method: "POST",
			body: JSON.stringify(image ? { image } : {}),
		}),

	status: () => apiFetch<UpdateStatus>("/settings/update-status"),

	/** The releases of the project, the newest first, with their notes (`GET /settings/changelog`). */
	changelog: (limit = 20) => apiFetch<Schema<"Changelog">>(`/settings/changelog?limit=${limit}`),

	schedule: () => apiFetch<Schema<"AutoUpdateSettings">>("/settings/auto-update"),

	saveSchedule: (body: Schema<"AutoUpdateRequest">) =>
		apiFetch<Schema<"AutoUpdateSettings">>("/settings/auto-update", {
			method: "PUT",
			body: JSON.stringify(body),
		}),
};

// ── Branding (IAM-028) ────────────────────────────────────────────────

export type Whitelabel = Schema<"WhitelabelSettings">;

export const whitelabelApi = {
	get: () => apiFetch<Whitelabel>("/whitelabel"),

	/** The same settings, read without a session: the sign-in pages show them. */
	public: () => apiFetch<Whitelabel>("/whitelabel/public"),

	update: (body: Schema<"UpdateWhitelabelRequest">) =>
		apiFetch<Whitelabel>("/whitelabel", {
			method: "PUT",
			body: JSON.stringify(body),
		}),

	/** Removes the uploaded logo or favicon: the file and the reference to it (P17.S26). */
	remove: (slot: "logo" | "favicon") =>
		apiFetch<Whitelabel>(`/whitelabel/${slot}`, { method: "DELETE" }),

	/** Forgets the name, the colors and both images, back to the panel's own look (P17.S26). */
	reset: () => apiFetch<Whitelabel>("/whitelabel", { method: "DELETE" }),

	/** Replaces the logo or the favicon with an uploaded PNG, SVG or ICO. The body names its own content type. */
	upload: (slot: "logo" | "favicon", file: File) => {
		const form = new FormData();
		form.append(slot, file);
		return apiFetch<Whitelabel>(`/whitelabel/${slot}`, { method: "POST", body: form, headers: {} });
	},
};

export type PreviewDeployment = Schema<"PreviewDeploymentResponse">;

export const previewDeploymentApi = {
	listByApp: (appId: string) =>
		apiFetchList<PreviewDeployment>(`/preview-deployments?application_id=${appId}`),

	// J-43: BE CreatePreviewDeploymentRequest (routers/preview_deployment.rs:68)
	// requires pull_request_comment_id (min 1) — serde would 422 without it.
	create: (body: {
		branch: string;
		pull_request_id: string;
		pull_request_number: string;
		pull_request_url: string;
		pull_request_title: string;
		pull_request_comment_id: string;
		application_id: string;
		app_name: string;
	}) =>
		apiFetch<PreviewDeployment>("/preview-deployments", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetch<{ ok: boolean }>(`/preview-deployments/${id}`, {
			method: "DELETE",
		}),

	/** Builds the head of the pull request again (PRV-005). */
	redeploy: (appId: string, previewId: string) =>
		apiFetch<{ status: string }>(`/applications/${appId}/preview-deploy/${previewId}/redeploy`, {
			method: "POST",
		}),
};

export type Rollback = Schema<"RollbackResponse">;

export const rollbackApi = {
	list: () => apiFetchList<Rollback>("/rollbacks"),

	/** The snapshots of one application. */
	listByApp: (appId: string) => apiFetchList<Rollback>(`/rollbacks?application_id=${appId}`),

	create: (body: { deployment_id: string; version?: number; image?: string }) =>
		apiFetch<Rollback>("/rollbacks", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	restore: (id: string) =>
		apiFetch<{ status: string }>(`/rollbacks/${id}/restore`, {
			method: "POST",
		}),

	delete: (id: string) =>
		apiFetch<{ ok: boolean }>(`/rollbacks/${id}`, {
			method: "DELETE",
		}),
};

// ── Variables, one by one (P15) ─────────────────────────────────────────

/** What has variables: an application, a compose, a team (`organizations`) or a server. */
export type VariableScope = "applications" | "compose" | "organizations" | "servers";

/** One variable as `GET /{scope}/{id}/env-vars` answers it (`VariableResponse`). */
export interface Variable {
	/** `null` for a line of the older blob that has no record yet. */
	id: string | null;
	key: string;
	/** The value, or `********` where the caller may not read it. */
	value: string;
	build_time: boolean;
	runtime: boolean;
	multiline: boolean;
	literal: boolean;
	preview: boolean;
	sort_order: number;
}

/** An application that takes a variable of a team or of a server. */
export interface AffectedApplication {
	application_id: string;
	name: string;
	environment_id: string;
	project_id: string;
	/** A change to the variable waits for its next deploy; nothing is deployed by a write. */
	needs_redeploy: boolean;
}

/** The answer of the list, of a bulk update and of an import. */
export interface VariableList {
	variables: Variable[];
	preview: boolean;
	/** Every value is `********`: the caller may not read them. */
	masked: boolean;
	/** The applications that take a variable of a team or of a server; empty for an application or a compose. */
	affected: AffectedApplication[];
}

/** A variable as it is written. A flag left out keeps its stored value on a change, and is on for a new one. */
export interface VariableInput {
	key: string;
	value: string;
	build_time?: boolean;
	runtime?: boolean;
	literal?: boolean;
	sort_order?: number;
}

/** A variable as a write answers it, with what a change reaches where the scope is shared. */
export type WrittenVariable = Variable & { affected?: AffectedApplication[] };

export const envVarsApi = {
	/** The variables in the order they were saved. `preview` reads the preview overlay of an application. */
	list: (scope: VariableScope, id: string, preview = false) =>
		apiFetch<VariableList>(`/${scope}/${id}/env-vars?preview=${preview}&order=saved`),

	create: (scope: VariableScope, id: string, body: VariableInput & { preview?: boolean }) =>
		apiFetch<WrittenVariable>(`/${scope}/${id}/env-vars`, {
			method: "POST",
			body: JSON.stringify(body),
		}),

	/** Changes what the body sets. */
	update: (scope: VariableScope, id: string, variableId: string, body: Partial<VariableInput>, preview = false) =>
		apiFetch<WrittenVariable>(`/${scope}/${id}/env-vars/${variableId}?preview=${preview}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	/** Forgets the variable. */
	remove: (scope: VariableScope, id: string, variableId: string, preview = false) =>
		apiFetch<{ ok: boolean; removed: string; affected: AffectedApplication[] }>(
			`/${scope}/${id}/env-vars/${variableId}?confirm=true&preview=${preview}`,
			{ method: "DELETE" },
		),

	/** Changes, adds and sorts many at once: a variable is changed where the scope has its record or its name, and added where it has neither. */
	bulk: (scope: VariableScope, id: string, body: { variables: (VariableInput & { id?: string | null })[]; preview?: boolean }) =>
		apiFetch<VariableList>(`/${scope}/${id}/env-vars/bulk`, {
			method: "POST",
			body: JSON.stringify(body),
		}),

	/** Replaces the whole set with a pasted `.env` text. A key that has a record keeps the flags the text cannot carry. */
	import: (scope: VariableScope, id: string, body: { env: string; preview?: boolean }) =>
		apiFetch<VariableList>(`/${scope}/${id}/env-vars/import`, {
			method: "POST",
			body: JSON.stringify(body),
		}),

	/** The variables as `.env` text. */
	export: (scope: VariableScope, id: string, preview = false) =>
		apiFetch<{ env: string; preview: boolean; masked: boolean }>(`/${scope}/${id}/env-vars/export?preview=${preview}&order=saved`),

	/**
	 * The names of the example environment of the repository of an application or of a compose
	 * (`POST …/env-vars/prefill`, ENV-012). Nothing is stored until the variables are saved.
	 */
	prefill: (scope: "applications" | "compose", id: string) =>
		apiFetch<Schema<"PrefillEnvResponse">>(`/${scope}/${id}/env-vars/prefill`, { method: "POST" }),
};

/** The vault provider an application or a compose is linked to (`LinkResponse`). */
export const secretManagerApi = {
	get: (scope: "applications" | "compose", id: string) =>
		apiFetch<Schema<"LinkResponse">>(`/${scope}/${id}/secret-manager`),

	/** Links the provider, replacing the link the resource had. It must be of the organization of the resource. */
	link: (scope: "applications" | "compose", id: string, vaultProviderId: string) =>
		apiFetch<Schema<"LinkResponse">>(`/${scope}/${id}/secret-manager`, {
			method: "PUT",
			body: JSON.stringify({ vault_provider_id: vaultProviderId }),
		}),

	unlink: (scope: "applications" | "compose", id: string) =>
		apiFetchRaw(`/${scope}/${id}/secret-manager`, { method: "DELETE" }),

	/** The names of the secrets of the linked provider; a value is never part of it. */
	secrets: (scope: "applications" | "compose", id: string) =>
		apiFetch<{ names: string[] }>(`/${scope}/${id}/secret-manager/secrets`),

	/** Adds a variable that refers to each secret of the linked provider which no variable has a name for. */
	import: (scope: "applications" | "compose", id: string) =>
		apiFetch<{ imported: string[]; kept: string[]; skipped: string[] }>(`/${scope}/${id}/secret-manager/import`, {
			method: "POST",
		}),
};

// ── Dependencies between the services of a project (APP-022) ──────────

/**
 * A service an edge may name: an application, a compose, or a database of the engine `engine`,
 * by the slug `GET /database-engines` gives it, which is the `service_type` the API takes.
 */
export type ProjectService =
	| { type: "application" | "compose"; id: string; name: string }
	| { type: "database"; engine: string; id: string; name: string };

export const dependenciesApi = {
	/** Every edge of the project, with the name of each service. */
	list: (projectId: string) =>
		apiFetchList<Schema<"DependencyResponse">>(`/projects/${projectId}/dependencies`),

	/**
	 * Says `service` depends on `dependsOn`. Both must be in the project: a cycle, a service
	 * depending on itself or a service of another project is a `422`, and an edge that stands is a `409`.
	 */
	add: (projectId: string, service: ProjectService, dependsOn: ProjectService) =>
		apiFetch<Schema<"DependencyResponse">>(`/projects/${projectId}/dependencies`, {
			method: "POST",
			body: JSON.stringify({
				service_type: service.type === "database" ? service.engine : service.type,
				service_id: service.id,
				depends_on_type: dependsOn.type === "database" ? dependsOn.engine : dependsOn.type,
				depends_on_id: dependsOn.id,
			}),
		}),

	/** Removes the edge. */
	remove: (projectId: string, dependencyId: string) =>
		apiFetch<void>(`/projects/${projectId}/dependencies/${dependencyId}`, { method: "DELETE" }),
};

// ── Alert history (NTF-029) ───────────────────────────────────────────

/** An alert the panel stored, with its state and how it was resolved. */
export type Alert = Schema<"AlertHistoryResponse">;

/** One page of the alert history (`PaginatedResponse_AlertHistoryResponse`). */
export interface AlertPage {
	data: Alert[];
	page: number;
	per_page: number;
	total: number;
	total_pages: number;
}

export const alertsApi = {
	/** The alerts, the newest first, by state (`open`, `resolved` or `closed`) and by severity (`info`, `warn` or `error`). */
	list: (filter: { state?: string; severity?: string; page?: number }) => {
		const query = new URLSearchParams();
		if (filter.state) query.set("state", filter.state);
		if (filter.severity) query.set("severity", filter.severity);
		if (filter.page) query.set("page", String(filter.page));
		return apiFetch<AlertPage>(`/notifications/alerts?${query.toString()}`);
	},

	/** Closes the alert. The note is kept with it. */
	close: (id: string, note?: string) =>
		apiFetch<Alert>(`/notifications/alerts/${id}/close`, {
			method: "POST",
			body: JSON.stringify(note ? { note } : {}),
		}),
};

// ── Groups (IAM-032, IAM-033) ─────────────────────────────────────────

/** A group of an organization: the permissions and the capabilities it grants, and who is listed in it. */
export type Group = Schema<"GroupResponse">;

/** Which capability means something on which kind of resource (`GET /capabilities`). */
export interface CapabilityMatrix {
	resources: { resource: string; capabilities: string[] }[];
}

/** A member of an organization (`MemberResponse`), as `GET /organizations/{id}/members` answers it. */
export interface OrgMember {
	id: string;
	organization_id: string;
	user_id: string;
	role: string;
	email: string | null;
	is_default: boolean;
	created_at: string;
}

export const groupsApi = {
	list: (orgId: string) => apiFetchList<Group>(`/organizations/${orgId}/groups`),

	/** Makes a group. Grants are `resource:action` and `resource.capability`; one that is neither is a `422`. */
	create: (orgId: string, body: Schema<"CreateGroupRequest">) =>
		apiFetch<Group>(`/organizations/${orgId}/groups`, {
			method: "POST",
			body: JSON.stringify(body),
		}),

	/** Changes what the body names: `permissions` and `capabilities` each replace the grants of the group. */
	update: (orgId: string, groupId: string, body: Schema<"UpdateGroupRequest">) =>
		apiFetch<Group>(`/organizations/${orgId}/groups/${groupId}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	/** Forgets the group. The `everyone` group of an organization cannot be deleted. */
	delete: (orgId: string, groupId: string) =>
		apiFetch<void>(`/organizations/${orgId}/groups/${groupId}`, { method: "DELETE" }),

	/** Lists users of the organization in the group. It holds from their next request on. */
	addMembers: (orgId: string, groupId: string, userIds: string[]) =>
		apiFetch<Group>(`/organizations/${orgId}/groups/${groupId}/members`, {
			method: "POST",
			body: JSON.stringify({ user_ids: userIds }),
		}),

	removeMember: (orgId: string, groupId: string, userId: string) =>
		apiFetch<void>(`/organizations/${orgId}/groups/${groupId}/members/${userId}`, {
			method: "DELETE",
		}),

	capabilities: () => apiFetch<CapabilityMatrix>("/capabilities"),
};

// ── The variables of the whole instance (ENV-011) ─────────────────────

/** An instance variable. The value of a secret is `********`: it is never answered. */
export type InstanceVariable = Schema<"InstanceVariableResponse">;

export const instanceVariablesApi = {
	list: async (): Promise<InstanceVariable[]> =>
		(await apiFetch<{ variables: InstanceVariable[] }>("/settings/instance-variables")).variables,

	/** Adds one. The name must be new, and a secret needs `OXPLOY_DATA_KEY` on the panel. */
	create: (body: Schema<"CreateInstanceVariableRequest">) =>
		apiFetch<InstanceVariable>("/settings/instance-variables", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	/** Changes what the body sets. A change that names no value keeps the stored one. */
	update: (id: string, body: Schema<"UpdateInstanceVariableRequest">) =>
		apiFetch<InstanceVariable>(`/settings/instance-variables/${id}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	/** Forgets the variable. A deploy of a resource that still refers to it fails afterwards. */
	remove: (id: string) =>
		apiFetch<void>(`/settings/instance-variables/${id}?confirm=true`, { method: "DELETE" }),
};

// ── Named terminal sessions (SRV-028, DCK-017) ────────────────────────

/** How a session reaches what it opens: a shell on a server, a shell started in a container, or the main process of a container. */
export type TerminalMode = "shell" | "exec" | "attach";

/** A session as `GET /terminals` answers it (`TerminalView`). It goes on when the browser that asked for it leaves. */
export interface TerminalSession {
	id: string;
	name: string;
	target:
		| { kind: "server"; server_id: string }
		| { kind: "container"; container_id: string; server_id: string | null };
	mode: TerminalMode;
	state: { state: "running" } | { state: "exited"; exit_code: number | null };
	server_id: string | null;
	created_by: string;
	created_at: string;
	/** Browsers attached to it now. */
	attached: number;
	scrollback_bytes: number;
	cols: number;
	rows: number;
}

/** What starts a session (`CreateTerminalRequest`). The local host is no target: it has no shell to open. */
export interface NewTerminal {
	name: string;
	server_id?: string;
	container_id?: string;
	mode?: TerminalMode;
	/** The command `exec` starts in the container. */
	command?: string;
	cols?: number;
	rows?: number;
}

/** What a command run through the API wrote and how it ended (`ExecuteResponse`). */
export type ExecuteResponse = Schema<"ExecuteResponse">;

export const terminalsApi = {
	/** The sessions the panel holds, the oldest first, among those the caller may open. */
	list: () => apiFetchList<TerminalSession>("/terminals"),

	/** Starts a session. Its name is unique on its target, and at most 64 letters, digits, dots, underscores or hyphens. */
	start: (body: NewTerminal) =>
		apiFetch<TerminalSession>("/terminals", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	/** Ends the session: what runs in it ends, and what it kept of the past is gone. */
	end: (id: string) =>
		apiFetch<void>(`/terminals/${id}`, {
			method: "DELETE",
			body: JSON.stringify({ confirm: true }),
		}),

	/** Runs one command on a server or in a container, and answers what it wrote and how it ended. Every run is in the audit log. */
	execute: (body: Schema<"ExecuteRequest">) =>
		apiFetch<Schema<"ExecuteResponse">>("/terminals/execute", {
			method: "POST",
			body: JSON.stringify(body),
		}),
};

// ── Automation (P20) ─────────────────────────────────────────────────

export interface AutomationProcedure {
	id: string;
	name: string;
	description?: string | null;
	stages: unknown;
	enabled: boolean;
	organization_id?: string | null;
	created_at: string;
	updated_at: string;
}

export interface AutomationAction {
	id: string;
	name: string;
	description?: string | null;
	runtime: string;
	script: string;
	image?: string | null;
	timeout_secs: number;
	memory_limit?: string | null;
	cpu_limit?: string | null;
	network: string;
	enabled: boolean;
	owner_user_id: string;
	organization_id?: string | null;
	created_at: string;
	updated_at: string;
}

export interface AutomationRun {
	id: string;
	kind: string;
	procedure_id?: string | null;
	action_id?: string | null;
	repo_id?: string | null;
	sync_id?: string | null;
	job_id?: string | null;
	status: string;
	stage_results: unknown;
	output?: string | null;
	error?: string | null;
	actor_user_id?: string | null;
	started_at?: string | null;
	finished_at?: string | null;
	created_at: string;
}

export interface AutomationSchedule {
	id: string;
	name: string;
	target_type: string;
	target_id: string;
	expression: string;
	cron_expression: string;
	timezone: string;
	enabled: boolean;
	last_run_at?: string | null;
	next_run_at?: string | null;
	created_at: string;
	updated_at: string;
}

export interface AutomationRepo {
	id: string;
	name: string;
	server_id?: string | null;
	git_url: string;
	branch?: string | null;
	repo_path?: string | null;
	script: string;
	enabled: boolean;
	last_run_at?: string | null;
	organization_id?: string | null;
	created_at: string;
	updated_at: string;
}

export interface AutomationSync {
	id: string;
	name: string;
	source_type: string;
	git_url?: string | null;
	branch?: string | null;
	repo_path?: string | null;
	server_id?: string | null;
	toml_text?: string | null;
	auto_apply: boolean;
	delete_enabled: boolean;
	pending_diff: unknown;
	last_applied_at?: string | null;
	organization_id?: string | null;
	created_at: string;
	updated_at: string;
}

export interface AutomationWebhook {
	id: string;
	name: string;
	target_type: string;
	target_id: string;
	branch_filter?: string | null;
	enabled: boolean;
	trigger_path: string;
	organization_id?: string | null;
	created_at: string;
	updated_at: string;
	secret?: string | null;
}

export interface AutomationRunAccepted {
	run_id: string;
	job_id: string;
	status: string;
}

export const automationApi = {
	listProcedures: () => apiFetchList<AutomationProcedure>("/automation/procedures"),
	createProcedure: (body: { name: string; description?: string; stages: unknown[][]; enabled?: boolean }) =>
		apiFetch<AutomationProcedure>("/automation/procedures", { method: "POST", body: JSON.stringify(body) }),
	deleteProcedure: (id: string) => apiFetchRaw(`/automation/procedures/${id}`, { method: "DELETE" }),
	runProcedure: (id: string) =>
		apiFetch<AutomationRunAccepted>(`/automation/procedures/${id}/run`, { method: "POST" }),

	listActions: () => apiFetchList<AutomationAction>("/automation/actions"),
	createAction: (body: {
		name: string;
		description?: string;
		runtime?: string;
		script: string;
		image?: string;
		timeout_secs?: number;
		memory_limit?: string;
		cpu_limit?: string;
		enabled?: boolean;
	}) => apiFetch<AutomationAction>("/automation/actions", { method: "POST", body: JSON.stringify(body) }),
	deleteAction: (id: string) => apiFetchRaw(`/automation/actions/${id}`, { method: "DELETE" }),
	runAction: (id: string) =>
		apiFetch<AutomationRunAccepted>(`/automation/actions/${id}/run`, { method: "POST" }),

	listRuns: () => apiFetchList<AutomationRun>("/automation/runs"),
	getRun: (id: string) => apiFetch<AutomationRun>(`/automation/runs/${id}`),
	cancelRun: (id: string) => apiFetch<AutomationRun>(`/automation/runs/${id}/cancel`, { method: "POST" }),

	batchPreview: (body: { kind: string; pattern: string }) =>
		apiFetch<{ matches: { id: string; name: string; app_name: string }[] }>("/automation/batch/preview", {
			method: "POST",
			body: JSON.stringify(body),
		}),
	batchRun: (body: { kind: string; pattern: string }) =>
		apiFetch<AutomationRunAccepted>("/automation/batch/run", { method: "POST", body: JSON.stringify(body) }),

	listSchedules: () => apiFetchList<AutomationSchedule>("/automation/schedules"),
	createSchedule: (body: {
		name: string;
		target_type: string;
		target_id: string;
		expression: string;
		timezone?: string;
		enabled?: boolean;
	}) => apiFetch<AutomationSchedule>("/automation/schedules", { method: "POST", body: JSON.stringify(body) }),
	deleteSchedule: (id: string) => apiFetchRaw(`/automation/schedules/${id}`, { method: "DELETE" }),

	listRepos: () => apiFetchList<AutomationRepo>("/automation/repos"),
	createRepo: (body: {
		name: string;
		server_id?: string;
		git_url: string;
		branch?: string;
		repo_path?: string;
		script: string;
		enabled?: boolean;
	}) => apiFetch<AutomationRepo>("/automation/repos", { method: "POST", body: JSON.stringify(body) }),
	deleteRepo: (id: string) => apiFetchRaw(`/automation/repos/${id}`, { method: "DELETE" }),
	runRepo: (id: string) => apiFetch<AutomationRunAccepted>(`/automation/repos/${id}/run`, { method: "POST" }),

	listSyncs: () => apiFetchList<AutomationSync>("/automation/syncs"),
	createSync: (body: {
		name: string;
		source_type: string;
		git_url?: string;
		branch?: string;
		repo_path?: string;
		server_id?: string;
		toml_text?: string;
		auto_apply?: boolean;
		delete_enabled?: boolean;
	}) => apiFetch<AutomationSync>("/automation/syncs", { method: "POST", body: JSON.stringify(body) }),
	deleteSync: (id: string) => apiFetchRaw(`/automation/syncs/${id}`, { method: "DELETE" }),
	previewSync: (id: string) =>
		apiFetch<{ diff: unknown; applied: boolean }>(`/automation/syncs/${id}/preview`, { method: "POST" }),
	applySync: (id: string) =>
		apiFetch<{ applied: unknown }>(`/automation/syncs/${id}/apply`, { method: "POST" }),
	commitBackSync: (id: string) =>
		apiFetch<{ commit: string }>(`/automation/syncs/${id}/commit-back`, { method: "POST" }),
	runSync: (id: string) => apiFetch<AutomationRunAccepted>(`/automation/syncs/${id}/run`, { method: "POST" }),

	listWebhooks: () => apiFetchList<AutomationWebhook>("/automation/webhooks"),
	createWebhook: (body: {
		name: string;
		target_type: string;
		target_id: string;
		branch_filter?: string;
		secret?: string;
	}) => apiFetch<AutomationWebhook>("/automation/webhooks", { method: "POST", body: JSON.stringify(body) }),
	deleteWebhook: (id: string) => apiFetchRaw(`/automation/webhooks/${id}`, { method: "DELETE" }),

	exportConfig: (body: { all?: boolean; organization_id?: string; resources?: { type: string; id: string }[] }) =>
		apiFetch<{ version: number; toml: string; resources: number }>("/config/export", {
			method: "POST",
			body: JSON.stringify(body),
		}),
	importConfig: (body: { toml: string; organization_id?: string }) =>
		apiFetch<{ applied: unknown }>("/config/import", { method: "POST", body: JSON.stringify(body) }),
	copyConfig: (body: { resource_type: string; id: string; name?: string }) =>
		apiFetch<{ id: string; name: string; type: string }>("/config/copy", {
			method: "POST",
			body: JSON.stringify(body),
		}),
};

/** One edge rule (P25.S01): expression and action are the domain wire format as JSON. */
export interface EdgeRule {
	id: string;
	project_id: string;
	environment_id: string | null;
	name: string;
	enabled: boolean;
	mode: string;
	expression: unknown;
	action: unknown;
	description: string;
	position: number;
	created_at: string;
	updated_at: string;
}

/** Per-project edge settings (P25.S01–S04). */
export interface EdgeSettings {
	fail_open: boolean;
	attack_mode_enabled: boolean;
	attack_difficulty: number;
	signature_mode: string;
	geoip_path: string | null;
	cache_enabled: boolean;
	cache_ttl_secs: number;
	cache_version: number;
}

/** One recorded edge hit (P25.S01/S02). */
export interface EdgeHit {
	id: string;
	application_id: string | null;
	kind: string;
	name: string;
	host: string | null;
	path: string | null;
	client_ip: string | null;
	decision: string;
	created_at: string;
}

/** The access gate of an application (P25.S03). */
export interface AccessGate {
	configured: boolean;
	application_id: string;
	enabled: boolean;
	mode: string | null;
	provider_id: string | null;
	team_domain: string | null;
	audience: string | null;
	allow_emails: string[];
	allow_groups: string[];
}

/** A domain's delivery profile and its check (P25.S04). */
export interface Delivery {
	domain_id: string;
	host: string;
	profile: string;
	connector: string | null;
	upstream: string | null;
	check_status: string;
	check_detail: string;
}

export interface EdgeRuleBody {
	name: string;
	environment_id?: string | null;
	enabled?: boolean;
	mode?: string;
	expression: unknown;
	action: unknown;
	position?: number;
}

export const edgeApi = {
	listRules: (projectId: string) => apiFetch<EdgeRule[]>(`/projects/${projectId}/edge-rules`),

	createRule: (projectId: string, body: EdgeRuleBody) =>
		apiFetch<EdgeRule>(`/projects/${projectId}/edge-rules`, {
			method: "POST",
			body: JSON.stringify(body),
		}),

	updateRule: (projectId: string, ruleId: string, body: EdgeRuleBody) =>
		apiFetch<EdgeRule>(`/projects/${projectId}/edge-rules/${ruleId}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	deleteRule: (projectId: string, ruleId: string) =>
		apiFetch<void>(`/projects/${projectId}/edge-rules/${ruleId}`, {
			method: "DELETE",
			body: JSON.stringify({ confirm: true }),
		}),

	evaluate: (projectId: string, body: { sample: unknown; environment_id?: string }) =>
		apiFetch<Record<string, unknown>>(`/projects/${projectId}/edge-rules/evaluate`, {
			method: "POST",
			body: JSON.stringify(body),
		}),

	validate: (projectId: string, body: { name: string; expression: unknown; action: unknown }) =>
		apiFetch<Record<string, unknown>>(`/projects/${projectId}/edge-rules/validate`, {
			method: "POST",
			body: JSON.stringify(body),
		}),

	getSettings: (projectId: string) => apiFetch<EdgeSettings>(`/projects/${projectId}/edge-settings`),

	updateSettings: (projectId: string, body: Partial<EdgeSettings>) =>
		apiFetch<EdgeSettings>(`/projects/${projectId}/edge-settings`, {
			method: "PUT",
			body: JSON.stringify(body),
		}),

	hits: (projectId: string) => apiFetch<EdgeHit[]>(`/projects/${projectId}/edge-hits?limit=30`),

	purgeCache: (projectId: string) =>
		apiFetch<{ cache_version: number; purged_at: string }>(`/projects/${projectId}/edge-cache/purge`, {
			method: "POST",
		}),

	signatures: () => apiFetch<Record<string, unknown>>("/edge/signatures"),

	getGate: (applicationId: string) => apiFetch<AccessGate>(`/applications/${applicationId}/access-gate`),

	putGate: (applicationId: string, body: Record<string, unknown>) =>
		apiFetch<AccessGate>(`/applications/${applicationId}/access-gate`, {
			method: "PUT",
			body: JSON.stringify(body),
		}),

	removeGate: (applicationId: string) =>
		apiFetch<AccessGate>(`/applications/${applicationId}/access-gate`, {
			method: "DELETE",
			body: JSON.stringify({ confirm: true }),
		}),

	gateSignOut: (applicationId: string) =>
		apiFetch<Record<string, unknown>>(`/applications/${applicationId}/access-gate/sign-out`, {
			method: "POST",
		}),

	getDelivery: (domainId: string) => apiFetch<Delivery>(`/domains/${domainId}/delivery`),

	updateDelivery: (domainId: string, body: { profile: string; connector?: string | null; upstream?: string | null }) =>
		apiFetch<Delivery>(`/domains/${domainId}/delivery`, {
			method: "PUT",
			body: JSON.stringify(body),
		}),
};
