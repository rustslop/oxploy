const API_BASE = "/api/v1";

interface PaginatedData<T> {
	data: T[];
	page: number;
	per_page: number;
	total: number;
	total_pages: number;
}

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

async function apiFetchList<T>(path: string): Promise<T[]> {
	const res = await apiFetch<PaginatedData<T> | T[]>(path);
	if (Array.isArray(res)) return res;
	return res.data;
}

export async function apiFetchRaw(
	path: string,
	options?: RequestInit,
): Promise<Response> {
	const res = await fetch(`${API_BASE}${path}`, {
		credentials: "include",
		headers: { "Content-Type": "application/json" },
		...options,
	});
	return res;
}

// ── Auth ──────────────────────────────────────────────────────────────

export interface LoginRequest {
	email: string;
	password: string;
}

export interface LoginResponse {
	mfa_required: boolean;
}

export interface Challenge2FARequest {
	code: string;
}

export const authApi = {
	login: (body: LoginRequest) =>
		apiFetch<LoginResponse>("/auth/login", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	register: (body: { email: string; password: string; first_name?: string; last_name?: string }) =>
		apiFetch<{ mfa_required: boolean }>("/auth/register", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	challenge2FA: (body: Challenge2FARequest & { email: string }) =>
		apiFetch<void>("/auth/2fa/challenge", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	challenge2FABackup: (body: { code: string; email: string }) =>
		apiFetch<void>("/auth/2fa/challenge/backup", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	logout: () =>
		apiFetch<void>("/auth/logout", { method: "POST" }),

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
};

// ── User / Profile ────────────────────────────────────────────────────

export interface User {
	id: string;
	email: string;
	is_admin: boolean;
	first_name: string | null;
	last_name: string | null;
	avatar_url: string | null;
	two_factor_enabled: boolean;
	created_at: string;
}

export const usersApi = {
	me: () => apiFetch<User>("/users/me"),

	list: () => apiFetch<User[]>("/users"),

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
};

// ── Organizations ──────────────────────────────────────────────────────

export interface Organization {
	id: string;
	name: string;
	slug: string | null;
	logo: string | null;
	owner_id: string;
}

export const organizationsApi = {
	list: () => apiFetch<Organization[]>("/organizations"),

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

export interface Project {
	id: string;
	name: string;
	description: string | null;
	organization_id: string;
	created_at: string;
	updated_at: string;
}

export const projectsApi = {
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

export interface Environment {
	id: string;
	name: string;
	description: string | null;
	project_id: string;
	created_at: string;
}

export const environmentsApi = {
	list: (projectId: string) =>
		apiFetch<Environment[]>(`/projects/${projectId}/environments`),

	create: (projectId: string, body: { name: string }) =>
		apiFetch<Environment>(`/projects/${projectId}/environments`, {
			method: "POST",
			body: JSON.stringify(body),
		}),
};

// ── Applications ──────────────────────────────────────────────────────

export interface Application {
	id: string;
	name: string;
	app_name: string;
	description: string | null;
	environment_id: string;
	server_id: string | null;
	build_type: string;
	source_type: string;
	application_status: string;
	repo_url: string | null;
	branch: string | null;
	created_at: string;
	updated_at: string;
}

export const applicationsApi = {
	list: () => apiFetchList<Application>("/applications"),

	listByEnv: (envId: string) =>
		apiFetch<Application[]>(`/applications?environment_id=${envId}`),

	get: (id: string) => apiFetch<Application>(`/applications/${id}`),

	create: (body: { name: string; project_id: string; description?: string; build_type?: string; source_type?: string; repo_url?: string; branch?: string }) =>
		apiFetch<Application>("/applications", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	update: (id: string, body: { name?: string; description?: string; build_type?: string; source_type?: string; repo_url?: string; branch?: string; env_vars?: Record<string, string> }) =>
		apiFetch<Application>(`/applications/${id}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/applications/${id}`, { method: "DELETE" }),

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

	saveEnvironment: (id: string, envVars: Record<string, string>) =>
		apiFetch<{ ok: boolean }>(`/applications/${id}/save-environment`, {
			method: "POST",
			body: JSON.stringify({ env_vars: envVars }),
		}),
};

// ── Compose ────────────────────────────────────────────────────────────

export interface Compose {
	id: string;
	name: string;
	description: string | null;
	compose_status: string;
	compose_source_type: string;
	environment_id: string;
	project_id: string;
	repo_url: string | null;
	branch: string | null;
	created_at: string;
	updated_at: string;
}

export const composeApi = {
	list: () => apiFetch<Compose[]>("/compose"),

	listByEnv: (envId: string) =>
		apiFetch<Compose[]>(`/compose?environment_id=${envId}`),

	get: (id: string) => apiFetch<Compose>(`/compose/${id}`),

	create: (body: { name: string; project_id: string; description?: string; compose_source_type?: string; compose_content?: string }) =>
		apiFetch<Compose>("/compose", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	update: (id: string, body: { name?: string; description?: string; compose_content?: string }) =>
		apiFetch<Compose>(`/compose/${id}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/compose/${id}`, { method: "DELETE" }),

	deploy: (id: string) =>
		apiFetch<{ ok: boolean }>(`/compose/${id}/deploy`, { method: "POST" }),

	stop: (id: string) =>
		apiFetch<{ ok: boolean }>(`/compose/${id}/stop`, { method: "POST" }),

	start: (id: string) =>
		apiFetch<{ ok: boolean }>(`/compose/${id}/start`, { method: "POST" }),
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
	is_preview_deployment: boolean | null;
	created_at: string;
	started_at: string | null;
	finished_at: string | null;
	error_message: string | null;
}

export const deploymentsApi = {
	list: () => apiFetchList<Deployment>("/deployments"),

	listByApp: (appId: string) =>
		apiFetch<Deployment[]>(`/deployments?application_id=${appId}`),

	listByCompose: (composeId: string) =>
		apiFetch<Deployment[]>(`/deployments?compose_id=${composeId}`),

	get: (id: string) => apiFetch<Deployment>(`/deployments/${id}`),
};

// ── Servers ───────────────────────────────────────────────────────────

export interface Server {
	id: string;
	name: string;
	description: string | null;
	ip_address: string;
	port: number;
	username: string;
	app_name: string;
	server_status: string;
	server_type: string;
	organization_id: string;
	created_at: string;
}

export const serversApi = {
	list: () => apiFetch<Server[]>("/servers"),

	get: (id: string) => apiFetch<Server>(`/servers/${id}`),

	create: (body: {
		name: string;
		ip_address: string;
		port: number;
		username: string;
		app_name: string;
		organization_id: string;
	}) =>
		apiFetch<Server>("/servers", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/servers/${id}`, { method: "DELETE" }),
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
	containers: () => apiFetch<DockerContainerSummary[]>("/docker/containers"),
	images: () => apiFetch<DockerImageSummary[]>("/docker/images"),
	networks: () => apiFetch<DockerNetworkSummary[]>("/docker/networks"),
	volumes: () => apiFetch<DockerVolumeSummary[]>("/docker/volumes"),
};

// ── Monitoring ────────────────────────────────────────────────────────

export interface HostStats {
	cpu_percent: number;
	memory_percent: number;
	disk_percent: number;
	uptime_seconds: number;
	total_memory_mb: number;
	used_memory_mb: number;
	total_disk_gb: number;
	used_disk_gb: number;
}

export const monitoringApi = {
	hostStats: () => apiFetch<HostStats>("/monitoring/host"),
};

// ── Schedules ─────────────────────────────────────────────────────────

export interface Schedule {
	id: string;
	name: string;
	description: string | null;
	cron_expression: string;
	schedule_type: string;
	command: string | null;
	enabled: boolean;
	created_at: string;
}

export const schedulesApi = {
	list: () => apiFetch<Schedule[]>("/schedules"),
};

// ── Notifications ─────────────────────────────────────────────────────

export interface Notification {
	id: string;
	name: string;
	notification_type: string;
	app_deploy: boolean;
	app_build_error: boolean;
	database_backup: boolean;
	volume_backup: boolean;
	created_at: string;
}

export const notificationsApi = {
	list: () => apiFetch<Notification[]>("/notifications"),

	create: (body: {
		name: string;
		notification_type: string;
		app_deploy?: boolean;
		app_build_error?: boolean;
		database_backup?: boolean;
		webhook_url?: string;
		slack_webhook_url?: string;
		discord_webhook_url?: string;
		telegram_chat_id?: string;
		telegram_bot_token?: string;
		email_address?: string;
		gotify_url?: string;
		gotify_token?: string;
		ntfy_url?: string;
		ntfy_topic?: string;
		organization_id: string;
	}) =>
		apiFetch<Notification>("/notifications", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/notifications/${id}`, { method: "DELETE" }),

	test: (id: string) =>
		apiFetch<{ ok: boolean }>(`/notifications/${id}/test`, { method: "POST" }),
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
	created_at: string;
}

export const registryApi = {
	list: () => apiFetch<Registry[]>("/registry"),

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

	delete: (id: string) =>
		apiFetchRaw(`/registry/${id}`, { method: "DELETE" }),
};

// ── SSH Keys ──────────────────────────────────────────────────────────

export interface SshKey {
	id: string;
	name: string;
	description: string | null;
	created_at: string;
	last_used_at: string | null;
}

export const sshKeysApi = {
	list: () => apiFetch<SshKey[]>("/ssh-keys"),

	get: (id: string) => apiFetch<SshKey>(`/ssh-keys/${id}`),

	create: (body: { name: string; description?: string; public_key: string }) =>
		apiFetch<SshKey>("/ssh-keys", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/ssh-keys/${id}`, { method: "DELETE" }),
};

// ── Git Providers ──────────────────────────────────────────────────

export interface GitProvider {
	id: string;
	name: string;
	type: string;
	url: string;
	organization_id: string;
	created_at: string;
}

export const gitProvidersApi = {
	list: () => apiFetch<GitProvider[]>("/git-providers"),

	create: (body: { name: string; type: string; url?: string; organization_id: string }) =>
		apiFetch<GitProvider>("/git-providers", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/git-providers/${id}`, { method: "DELETE" }),
};

// ── Certificates ───────────────────────────────────────────────────

export interface Certificate {
	id: string;
	name: string;
	certificate_type: string;
	expires_at: string | null;
	organization_id: string;
	created_at: string;
}

export const certificatesApi = {
	list: () => apiFetch<Certificate[]>("/certificates"),

	get: (id: string) => apiFetch<Certificate>(`/certificates/${id}`),

	delete: (id: string) =>
		apiFetchRaw(`/certificates/${id}`, { method: "DELETE" }),
};

// ── Swarm ────────────────────────────────────────────────────────────

export interface SwarmService {
	id: string;
	name: string;
	image: string | null;
	replicas: number;
}

export interface SwarmNode {
	id: string;
	hostname: string | null;
	role: string | null;
	status: string | null;
	availability: string | null;
}

export const swarmApi = {
	listServices: () => apiFetch<SwarmService[]>("/swarm/services"),

	listNodes: () => apiFetch<SwarmNode[]>("/swarm/nodes"),
};

// ── Tags ──────────────────────────────────────────────────────────────

export interface Tag {
	id: string;
	name: string;
	color: string | null;
}

export const tagsApi = {
	list: () => apiFetch<Tag[]>("/tags"),

	create: (body: { name: string; color?: string }) =>
		apiFetch<Tag>("/tags", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	delete: (id: string) => apiFetchRaw(`/tags/${id}`, { method: "DELETE" }),
};

// ── Destinations ──────────────────────────────────────────────────────

export interface Destination {
	id: string;
	name: string;
	type: string;
	endpoint: string;
	bucket: string | null;
}

export const destinationsApi = {
	list: () => apiFetch<Destination[]>("/destinations"),

	create: (body: { name: string; type: string; endpoint: string; bucket?: string; access_key?: string; secret_key?: string }) =>
		apiFetch<Destination>("/destinations", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	delete: (id: string) => apiFetchRaw(`/destinations/${id}`, { method: "DELETE" }),
};

// ── Cluster ───────────────────────────────────────────────────────────

export const clusterApi = {
	status: () => apiFetch<{ nodes: number; managers: number; workers: number }>("/cluster/status"),

	join: (body: { remote_address: string; join_token: string }) =>
		apiFetch<void>("/cluster/join", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	leave: () => apiFetch<void>("/cluster/leave", { method: "POST" }),
};

// ── AI ────────────────────────────────────────────────────────────────

export interface AiProvider {
	id: string;
	name: string;
	provider_type: string;
	api_key: string | null;
	model: string | null;
}

export const aiApi = {
	list: () => apiFetch<AiProvider[]>("/ai"),

	create: (body: { name: string; provider_type: string; api_key?: string; model?: string }) =>
		apiFetch<AiProvider>("/ai", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	delete: (id: string) => apiFetchRaw(`/ai/${id}`, { method: "DELETE" }),
};

// ── Server Settings ───────────────────────────────────────────────────

export interface ServerSettings {
	traefik_ports: number[];
	server_ip: string | null;
	auto_update: boolean;
	monitoring_enabled: boolean;
}

export const serverSettingsApi = {
	get: () => apiFetch<ServerSettings>("/settings"),

	update: (body: Partial<ServerSettings>) =>
		apiFetch<ServerSettings>("/settings", {
			method: "PATCH",
			body: JSON.stringify(body),
		}),
};
