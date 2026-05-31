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

export async function apiFetchList<T>(path: string): Promise<T[]> {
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

	generateBackupCodes: (body: { password: string }) =>
		apiFetch<{ recovery_codes: string[] }>("/auth/2fa/backup-codes", {
			method: "POST",
			body: JSON.stringify(body),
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
	list: () => apiFetchList<Organization>("/organizations"),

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
		apiFetchList<Environment>(`/projects/${projectId}/environments`),

	create: (projectId: string, body: { name: string }) =>
		apiFetch<Environment>(`/projects/${projectId}/environments`, {
			method: "POST",
			body: JSON.stringify(body),
		}),
};

// ── Applications ──────────────────────────────────────────────────────

/** Docker Swarm health check configuration (matches Docker API HealthConfig) */
export interface HealthCheckSwarm {
	/** Test commands (e.g. ["CMD-SHELL", "curl -f http://localhost:3000/health"]) */
	Test: string[];
	/** Time between health checks in nanoseconds */
	Interval?: number;
	/** Maximum time to wait for health check response in nanoseconds */
	Timeout?: number;
	/** Initial grace period before health checks begin in nanoseconds */
	StartPeriod?: number;
	/** Number of consecutive failures needed to consider container unhealthy */
	Retries?: number;
}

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
	build_secrets: string | null;
	docker_image: string | null;
	registry_url: string | null;
	git_source_id: string | null;
	auto_deploy: boolean;
	clean_cache: boolean;
	cpu_limit: number | null;
	memory_limit: number | null;
	restart_policy: string | null;
	health_check_path: string | null;
	health_check_swarm: HealthCheckSwarm | null;
	privileged: boolean | null;
	network_mode: string | null;
	replicas: number;
	registry_id: string | null;
	icon: string | null;
	refresh_token: string | null;
	created_at: string;
	updated_at: string;
}

export const applicationsApi = {
	list: () => apiFetchList<Application>("/applications"),

	listByEnv: (envId: string) =>
		apiFetchList<Application>(`/applications?environment_id=${envId}`),

	get: (id: string) => apiFetch<Application>(`/applications/${id}`),

	create: (body: { name: string; project_id: string; description?: string; build_type?: string; source_type?: string; repo_url?: string; branch?: string }) =>
		apiFetch<Application>("/applications", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	update: (id: string, body: Partial<Application>) =>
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

		updateHealthCheck: (id: string, healthCheckSwarm: HealthCheckSwarm | null) =>
			apiFetch<Application>(`/applications/${id}`, {
				method: "PATCH",
				body: JSON.stringify({ health_check_swarm: healthCheckSwarm }),
			}),

		saveBuildType: (id: string, body: {
			build_type: string;
			publish_directory?: string | null;
			dockerfile?: string | null;
			docker_context_path?: string | null;
			docker_build_stage?: string | null;
			heroku_version?: string | null;
			is_static_spa?: boolean | null;
			railpack_version?: string | null;
		}) =>
			apiFetch<{ ok: boolean }>(`/applications/${id}/build-type`, {
				method: "PUT",
				body: JSON.stringify(body),
			}),

		clearDeployments: (id: string) =>
			apiFetch<{ ok: boolean }>(`/applications/${id}/clear-deployments`, {
				method: "POST",
			}),

		killBuild: (id: string) =>
			apiFetch<{ ok: boolean }>(`/applications/${id}/kill-build`, {
				method: "POST",
			}),

		cancelDeployment: (id: string) =>
			apiFetch<{ ok: boolean }>(`/applications/${id}/cancel-deployment`, {
				method: "POST",
			}),

		refreshToken: (id: string) =>
			apiFetch<{ ok: boolean; refresh_token: string }>(`/applications/${id}/refresh-token`, {
				method: "POST",
			}),
	};

// ── Compose ────────────────────────────────────────────────────────────

export interface Compose {
	id: string;
	name: string;
	description: string | null;
	compose_status: string;
	compose_source_type: string;
	compose_content: string | null;
	environment_id: string;
	project_id: string;
	server_id: string | null;
	repo_url: string | null;
	branch: string | null;
	created_at: string;
	updated_at: string;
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

export interface DeploymentRollback {
	rollback_id: string;
	version: number | null;
	image: string | null;
}

export interface Deployment {
	id: string;
	title: string;
	description: string | null;
	status: string | null;
	log_path: string | null;
	application_id: string | null;
	compose_id: string | null;
	server_id: string | null;
	build_server_id: string | null;
	is_preview_deployment: boolean | null;
	pid: number | null;
	rollback: DeploymentRollback | null;
	created_at: string;
	started_at: string | null;
	finished_at: string | null;
	error_message: string | null;
}

export const deploymentsApi = {
	list: () => apiFetchList<Deployment>("/deployments"),

	listByApp: (appId: string) =>
		apiFetchList<Deployment>(`/deployments?application_id=${appId}`),

	listByCompose: (composeId: string) =>
		apiFetchList<Deployment>(`/deployments?compose_id=${composeId}`),

	get: (id: string) => apiFetch<Deployment>(`/deployments/${id}`),

	delete: (id: string) =>
		apiFetch<{ ok: boolean }>(`/deployments/${id}`, { method: "DELETE" }),

	killProcess: (id: string) =>
		apiFetch<{ ok: boolean }>(`/deployments/${id}/kill`, { method: "POST" }),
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
	ssh_key_id: string | null;
	docker_path: string | null;
	docker_version: string | null;
	containers_count: number | null;
	images_count: number | null;
	swarm_active: boolean | null;
	last_connected_at: string | null;
	created_at: string;
}

export interface ServerStats {
	cpu_percent: number;
	memory_percent: number;
	memory_used_mb: number;
	memory_total_mb: number;
	disk_percent: number;
	disk_used_gb: number;
	disk_total_gb: number;
}

export const serversApi = {
	list: () => apiFetchList<Server>("/servers"),

	get: (id: string) => apiFetch<Server>(`/servers/${id}`),

	stats: (id: string) => apiFetch<ServerStats>(`/servers/${id}/stats`),

	create: (body: {
		name: string;
		ip_address: string;
		port: number;
		username: string;
		app_name: string;
		organization_id: string;
		ssh_key_id?: string | null;
		docker_path?: string | null;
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
		docker_path?: string | null;
	}) =>
		apiFetch<Server>(`/servers/${id}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/servers/${id}`, { method: "DELETE" }),

	testConnection: (id: string) =>
		apiFetch<{ ok: boolean; docker_version: string | null }>(`/servers/${id}/test`, { method: "POST" }),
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

export interface DockerDiskUsageItem {
	type: string;
	totalCount: number;
	active: number;
	size: string;
	reclaimable: string;
	sizeBytes: number;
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

	diskUsage: (serverId?: string) => {
		const params = serverId ? `?server_id=${serverId}` : "";
		return apiFetch<DockerDiskUsageItem[]>(`/docker/disk-usage${params}`);
	},

	cleanUnusedImages: (serverId?: string) =>
		apiFetch<{ ok: boolean }>("/docker/cleanup/images", {
			method: "POST",
			body: JSON.stringify({ server_id: serverId }),
		}),

	cleanUnusedVolumes: (serverId?: string) =>
		apiFetch<{ ok: boolean }>("/docker/cleanup/volumes", {
			method: "POST",
			body: JSON.stringify({ server_id: serverId }),
		}),

	cleanStoppedContainers: (serverId?: string) =>
		apiFetch<{ ok: boolean }>("/docker/cleanup/containers", {
			method: "POST",
			body: JSON.stringify({ server_id: serverId }),
		}),

	cleanDockerBuilder: (serverId?: string) =>
		apiFetch<{ ok: boolean }>("/docker/cleanup/builder", {
			method: "POST",
			body: JSON.stringify({ server_id: serverId }),
		}),

	cleanMonitoring: () =>
		apiFetch<{ ok: boolean }>("/docker/cleanup/monitoring", { method: "POST" }),

	cleanAll: (serverId?: string) =>
		apiFetch<{ ok: boolean }>("/docker/cleanup/all", {
			method: "POST",
			body: JSON.stringify({ server_id: serverId }),
		}),

	cleanPatchRepos: (serverId?: string) =>
		apiFetch<{ ok: boolean }>("/docker/cleanup/patch-repos", {
			method: "POST",
			body: JSON.stringify({ server_id: serverId }),
		}),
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

export interface ContainerStats {
	id: string;
	name: string;
	cpu_percent: number;
	memory_percent: number;
	memory_used_mb: number;
	memory_total_mb: number;
	network_in_mb: number;
	network_out_mb: number;
	block_read_mb: number;
	block_write_mb: number;
}

export const monitoringApi = {
	hostStats: () => apiFetch<HostStats>("/monitoring/host"),
	containerStats: () => apiFetch<ContainerStats[]>("/monitoring/containers"),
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

export const accessLogsApi = {
	list: (params?: AccessLogParams) => {
		const qs = new URLSearchParams();
		if (params?.status) qs.set("status", params.status);
		if (params?.search) qs.set("search", params.search);
		if (params?.startDate) qs.set("startDate", params.startDate);
		if (params?.endDate) qs.set("endDate", params.endDate);
		if (params?.page) qs.set("page", String(params.page));
		if (params?.perPage) qs.set("perPage", String(params.perPage));
		if (params?.sort) qs.set("sort", params.sort);
		const query = qs.toString();
		return apiFetch<AccessLogResponse>(`/monitoring/access-logs${query ? `?${query}` : ""}`);
	},

	summary: () => apiFetch<AccessLogSummary>("/monitoring/access-logs/summary"),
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
	list: () => apiFetchList<Schedule>("/schedules"),

	create: (body: {
		name: string;
		cron_expression: string;
		schedule_type: string;
		command?: string;
	}) =>
		apiFetch<Schedule>("/schedules", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/schedules/${id}`, { method: "DELETE" }),
};

// ── Backups ──────────────────────────────────────────────────────────

export interface Backup {
	id: string;
	service_type: string;
	service_id: string;
	schedule: string | null;
	enabled: boolean;
	created_at: string;
	updated_at: string;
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
}

export const backupApi = {
	list: () => apiFetchList<Backup>("/backups"),
	listByService: (serviceId: string) => apiFetchList<Backup>(`/backups?service_id=${serviceId}`),
	get: (id: string) => apiFetch<Backup>(`/backups/${id}`),
	create: (body: CreateBackupBody) => apiFetch<Backup>("/backups", { method: "POST", body: JSON.stringify(body) }),
	delete: (id: string) => apiFetch<{ ok: boolean }>(`/backups/${id}`, { method: "DELETE" }),
	restore: (id: string) => apiFetch<{ ok: boolean }>(`/backups/${id}/restore`, { method: "POST" }),
	manual: (id: string, dbType: string) => apiFetch<{ ok: boolean }>(`/backups/${id}/manual/${dbType}`, { method: "POST" }),
};

export interface VolumeBackup {
	id: string;
	name: string;
	volume_name: string;
	prefix: string;
	service_type: string;
	app_name: string;
	cron_expression: string;
	turn_off: boolean;
	enabled: boolean;
	application_id: string | null;
	destination_id: string | null;
	created_at: string;
}

export interface CreateVolumeBackupBody {
	name: string;
	volume_name: string;
	prefix?: string;
	service_type: string;
	app_name?: string;
	cron_expression: string;
	turn_off?: boolean;
	destination_id?: string;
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
	list: () => apiFetchList<Notification>("/notifications"),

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
	list: () => apiFetchList<SshKey>("/ssh-keys"),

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
	list: () => apiFetchList<GitProvider>("/git-providers"),

	listByType: (type: string) =>
		apiFetchList<GitProvider>(`/git-providers?type=${type}`),

	create: (body: { name: string; type: string; url?: string; organization_id: string }) =>
		apiFetch<GitProvider>("/git-providers", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/git-providers/${id}`, { method: "DELETE" }),
};

// ── Git Source (Repositories, Branches, Provider Forms) ────────────

export interface GitRepository {
	name: string;
	full_name: string;
	owner: string;
	url: string;
	private: boolean | null;
}

export interface GitBranch {
	name: string;
}

export const gitSourceApi = {
	getRepositories: (providerId: string, type: string) =>
		apiFetchList<GitRepository>(`/git-providers/${providerId}/${type}/repositories`),

	getBranches: (providerId: string, type: string, owner: string, repo: string) =>
		apiFetchList<GitBranch>(`/git-providers/${providerId}/${type}/branches?owner=${encodeURIComponent(owner)}&repo=${encodeURIComponent(repo)}`),

	saveGithub: (applicationId: string, body: Record<string, unknown>) =>
		apiFetch<{ ok: boolean }>(`/applications/${applicationId}/source/github`, {
			method: "PUT",
			body: JSON.stringify(body),
		}),

	saveGitlab: (applicationId: string, body: Record<string, unknown>) =>
		apiFetch<{ ok: boolean }>(`/applications/${applicationId}/source/gitlab`, {
			method: "PUT",
			body: JSON.stringify(body),
		}),

	saveBitbucket: (applicationId: string, body: Record<string, unknown>) =>
		apiFetch<{ ok: boolean }>(`/applications/${applicationId}/source/bitbucket`, {
			method: "PUT",
			body: JSON.stringify(body),
		}),

	saveGitea: (applicationId: string, body: Record<string, unknown>) =>
		apiFetch<{ ok: boolean }>(`/applications/${applicationId}/source/gitea`, {
			method: "PUT",
			body: JSON.stringify(body),
		}),

	saveGit: (applicationId: string, body: Record<string, unknown>) =>
		apiFetch<{ ok: boolean }>(`/applications/${applicationId}/source/git`, {
			method: "PUT",
			body: JSON.stringify(body),
		}),

	saveDocker: (applicationId: string, body: Record<string, unknown>) =>
		apiFetch<{ ok: boolean }>(`/applications/${applicationId}/source/docker`, {
			method: "PUT",
			body: JSON.stringify(body),
		}),

	uploadZip: (applicationId: string, formData: FormData) =>
		apiFetch<{ ok: boolean }>(`/applications/${applicationId}/source/upload`, {
			method: "POST",
			body: formData,
			headers: {},
		}),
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
	list: () => apiFetchList<Certificate>("/certificates"),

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

/** Rich swarm node data from Docker Swarm API (matches Dokploy SwarmList) */
export interface SwarmNodeDetail {
	/** Docker node ID */
	ID: string;
	/** Hostname of the node */
	Hostname: string;
	/** Availability: active, pause, drain */
	Availability: string;
	/** Docker engine version */
	EngineVersion: string;
	/** Node status: Ready, Down, Unknown */
	Status: string;
	/** Manager status: Leader, Reachable, or empty string for workers */
	ManagerStatus: string;
	/** TLS status */
	TLSStatus: string;
}

/** Full node info from Docker inspect (matches Dokploy NodeInfo) */
export interface SwarmNodeInfo {
	ID: string;
	Description: {
		Hostname: string;
		Platform: { Architecture: string; OS: string };
		Resources: { NanoCPUs: number; MemoryBytes: number };
		Engine: { EngineVersion: string; Plugins: Array<{ Type: string; Name: string }> };
	};
	Spec: {
		Role: string;
		Availability: string;
		Labels: Record<string, string>;
	};
	Status: {
		State: string;
		Addr: string;
	};
	ManagerStatus?: {
		Leader: boolean;
		Reachability: string;
		Addr: string;
	};
	CreatedAt: string;
	UpdatedAt: string;
}

export const swarmApi = {
	listServices: () => apiFetchList<SwarmService>("/swarm/services"),

	listNodes: () => apiFetchList<SwarmNode>("/swarm/nodes"),

	/** List detailed swarm nodes (matches Dokploy cluster.getNodes) */
	listDetailedNodes: (serverId?: string) => {
		const params = serverId ? `?server_id=${serverId}` : "";
		return apiFetchList<SwarmNodeDetail>(`/swarm/nodes/detailed${params}`);
	},

	/** Get full node info by ID (matches Dokploy swarm.getNodeInfo) */
	getNodeInfo: (nodeId: string, serverId?: string) => {
		const params = serverId ? `?server_id=${serverId}` : "";
		return apiFetch<SwarmNodeInfo>(`/swarm/nodes/${nodeId}${params}`);
	},

	/** Remove a worker node from the swarm (matches Dokploy cluster.removeWorker) */
	removeNode: (nodeId: string, serverId?: string) =>
		apiFetch<void>(`/swarm/nodes/${nodeId}`, {
			method: "DELETE",
			body: JSON.stringify({ server_id: serverId }),
		}),
};

// ── Tags ──────────────────────────────────────────────────────────────

export interface Tag {
	id: string;
	name: string;
	color: string | null;
}

export const tagsApi = {
	list: () => apiFetchList<Tag>("/tags"),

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
	list: () => apiFetchList<Destination>("/destinations"),

	create: (body: { name: string; type: string; endpoint: string; bucket?: string; access_key?: string; secret_key?: string }) =>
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

function createDatabaseApi(prefix: DatabaseServiceType) {
	return {
		list: () => apiFetchList<DatabaseService>(`/${prefix}`),

		listByEnv: (envId: string) =>
			apiFetchList<DatabaseService>(`/${prefix}?environment_id=${envId}`),

		get: (id: string) => apiFetch<DatabaseService>(`/${prefix}/${id}`),

		create: (body: CreateDatabaseBody) =>
			apiFetch<DatabaseService>(`/${prefix}`, {
				method: "POST",
				body: JSON.stringify(body),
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
	};
}

export const postgresApi = createDatabaseApi("postgres");
export const mysqlApi = createDatabaseApi("mysql");
export const mariadbApi = createDatabaseApi("mariadb");
export const mongoApi = createDatabaseApi("mongo");
export const redisApi = createDatabaseApi("redis");
export const libsqlApi = createDatabaseApi("libsql");

export const databaseApis: Record<DatabaseServiceType, ReturnType<typeof createDatabaseApi>> = {
	postgres: postgresApi,
	mysql: mysqlApi,
	mariadb: mariadbApi,
	mongo: mongoApi,
	redis: redisApi,
	libsql: libsqlApi,
};

// ── Domains ────────────────────────────────────────────────────────────

export interface Domain {
	id: string;
	host: string;
	path: string | null;
	port: number;
	https: boolean;
	certificate_type: string | null;
	service_name: string | null;
	custom_entrypoint: string | null;
	internal_path: string | null;
	strip_path: boolean;
	middlewares: string[];
	application_id: string | null;
	compose_id: string | null;
	created_at: string;
	updated_at: string | null;
}

export interface DomainValidationResult {
	isValid: boolean;
	error?: string;
	resolvedIp?: string;
	cdnProvider?: string;
}

export const domainsApi = {
	list: () => apiFetchList<Domain>("/domains"),

	listByApp: (appId: string) =>
		apiFetchList<Domain>(`/domains?application_id=${appId}`),

	listByCompose: (composeId: string) =>
		apiFetchList<Domain>(`/domains?compose_id=${composeId}`),

	get: (id: string) => apiFetch<Domain>(`/domains/${id}`),

	create: (body: { host: string; path?: string; port?: number; https?: boolean; certificate_type?: string; application_id?: string; compose_id?: string; service_name?: string; custom_entrypoint?: string; internal_path?: string; strip_path?: boolean; middlewares?: string[] }) =>
		apiFetch<Domain>("/domains", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	update: (id: string, body: Record<string, unknown>) =>
		apiFetch<Domain>(`/domains/${id}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/domains/${id}`, { method: "DELETE" }),

	validate: (domain: string) =>
		apiFetch<DomainValidationResult>("/domains/validate", {
			method: "POST",
			body: JSON.stringify({ domain }),
		}),
};

// ── Cluster ───────────────────────────────────────────────────────────

export const clusterApi = {
	status: () => apiFetch<{ nodes: number; managers: number; workers: number }>("/cluster/status"),

	join: (body: { remote_address: string; remote_port?: number; join_token: string }) =>
		apiFetch<void>("/cluster/join", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	leave: () => apiFetch<void>("/cluster/leave", { method: "POST" }),

	leaveNode: (nodeId: string) =>
		apiFetch<void>(`/cluster/nodes/${nodeId}/leave`, { method: "DELETE" }),

	removeNode: (nodeId: string) =>
		apiFetch<void>(`/cluster/nodes/${nodeId}`, { method: "DELETE" }),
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
	list: () => apiFetchList<AiProvider>("/ai"),

	create: (body: { name: string; provider_type: string; api_key?: string; model?: string }) =>
		apiFetch<AiProvider>("/ai", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	delete: (id: string) => apiFetchRaw(`/ai/${id}`, { method: "DELETE" }),
};

// ── Mounts ──────────────────────────────────────────────────────────

/** Mount type: bind mount, named Docker volume, or file mount */
export type MountType = "bind" | "volume" | "file";

/** Service type that can own mounts */
export type MountServiceType =
	| "application"
	| "compose"
	| "libsql"
	| "mariadb"
	| "mongo"
	| "mysql"
	| "postgres"
	| "redis";

export interface Mount {
	id: string;
	service_id: string;
	mount_path: string;
	mount_type: MountType;
	host_path: string | null;
	volume_name: string | null;
	file_path: string | null;
	content: string | null;
	service_type: MountServiceType;
	created_at: string;
	updated_at: string;
}

export interface CreateMountBody {
	service_id: string;
	service_type: MountServiceType;
	mount_type: MountType;
	mount_path: string;
	host_path?: string;
	volume_name?: string;
	file_path?: string;
	content?: string;
}

export interface UpdateMountBody {
	mount_type: MountType;
	mount_path?: string;
	host_path?: string;
	volume_name?: string;
	file_path?: string;
	content?: string;
}

export const mountsApi = {
	list: (serviceId: string) =>
		apiFetchList<Mount>(`/mounts?service_id=${serviceId}`),

	get: (id: string) =>
		apiFetch<Mount>(`/mounts/${id}`),

	create: (body: CreateMountBody) =>
		apiFetch<Mount>("/mounts", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	update: (id: string, body: UpdateMountBody) =>
		apiFetch<Mount>(`/mounts/${id}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/mounts/${id}`, { method: "DELETE" }),
};

// ── Ports ───────────────────────────────────────────────────────────

/** Publish mode for Docker Swarm port publishing */
export type PortPublishMode = "ingress" | "host";

/** Network protocol for port mapping */
export type PortProtocol = "tcp" | "udp";

export interface Port {
	id: string;
	application_id: string;
	published_port: number;
	publish_mode: PortPublishMode;
	target_port: number;
	protocol: PortProtocol;
}

export interface CreatePortBody {
	application_id: string;
	published_port: number;
	publish_mode: PortPublishMode;
	target_port: number;
	protocol: PortProtocol;
}

export interface UpdatePortBody {
	id: string;
	published_port: number;
	publish_mode: PortPublishMode;
	target_port: number;
	protocol: PortProtocol;
}

export const portsApi = {
	list: (applicationId: string) =>
		apiFetchList<Port>(`/ports?application_id=${applicationId}`),

	one: (id: string) =>
		apiFetch<Port>(`/ports/${id}`),

	create: (body: CreatePortBody) =>
		apiFetch<Port>("/ports", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	update: (body: UpdatePortBody) =>
		apiFetch<Port>(`/ports/${body.id}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/ports/${id}`, { method: "DELETE" }),
};

// ── Security ────────────────────────────────────────────────────────

export interface SecurityCredential {
	securityId: string;
	username: string;
	password: string;
	createdAt: string;
	applicationId: string;
}

export interface CreateSecurityBody {
	applicationId: string;
	username: string;
	password: string;
}

export interface UpdateSecurityBody {
	securityId: string;
	username: string;
	password: string;
}

export const securityApi = {
	list: (applicationId: string) =>
		apiFetchList<SecurityCredential>(`/security?application_id=${applicationId}`),

	one: (securityId: string) =>
		apiFetch<SecurityCredential>(`/security/${securityId}`),

	create: (body: CreateSecurityBody) =>
		apiFetch<SecurityCredential>("/security", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	update: (body: UpdateSecurityBody) =>
		apiFetch<SecurityCredential>(`/security/${body.securityId}`, {
			method: "PUT",
			body: JSON.stringify(body),
		}),

	delete: (securityId: string) =>
		apiFetchRaw(`/security/${securityId}`, { method: "DELETE" }),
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

	getTraefikConfig: () => apiFetch<{ config: string }>("/settings/traefik/config"),

	updateTraefikConfig: (config: string) =>
		apiFetch<{ config: string }>("/settings/traefik/config", {
			method: "PUT",
			body: JSON.stringify({ config }),
		}),

	reloadTraefik: () =>
		apiFetch<{ ok: boolean }>("/settings/reload-traefik", {
			method: "POST",
		}),
};

export interface PreviewDeploymentDomain {
	domain_id: string;
	host: string;
	path: string | null;
	https: boolean;
}

export interface PreviewDeployment {
	id: string;
	preview_deployment_id: string;
	branch: string;
	pull_request_id: string;
	pull_request_number: string;
	pull_request_url: string;
	pull_request_title: string;
	app_name: string;
	application_id: string;
	preview_status: string;
	status: string;
	server_id: string | null;
	domain: PreviewDeploymentDomain | null;
	created_at: string;
}

export const previewDeploymentApi = {
	listByApp: (appId: string) =>
		apiFetchList<PreviewDeployment>(`/preview-deployments?application_id=${appId}`),

	get: (id: string) =>
		apiFetch<PreviewDeployment>(`/preview-deployments/${id}`),

	create: (body: {
		branch: string;
		pull_request_id: string;
		pull_request_number: string;
		pull_request_url: string;
		pull_request_title: string;
		application_id: string;
		app_name: string;
	}) =>
		apiFetch<PreviewDeployment>("/preview-deployments", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	redeploy: (id: string) =>
		apiFetch<{ ok: boolean }>(`/preview-deployments/${id}/redeploy`, {
			method: "POST",
		}),

	delete: (id: string) =>
		apiFetch<{ ok: boolean }>(`/preview-deployments/${id}`, {
			method: "DELETE",
		}),
};

export interface Rollback {
	id: string;
	deployment_id: string;
	version: number | null;
	image: string | null;
	created_at: string;
}

export const rollbackApi = {
	list: () => apiFetchList<Rollback>("/rollbacks"),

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

// ── Redirects ──────────────────────────────────────────────────────────

export interface Redirect {
	id: string;
	regex: string;
	replacement: string;
	permanent: boolean;
	application_id: string;
	created_at: string;
}

export interface CreateRedirectBody {
	application_id: string;
	regex: string;
	replacement: string;
	permanent?: boolean;
}

export interface UpdateRedirectBody {
	regex: string;
	replacement: string;
	permanent: boolean;
}

export const redirectsApi = {
	list: (applicationId: string) =>
		apiFetchList<Redirect>(`/redirects?application_id=${applicationId}`),

	get: (id: string) =>
		apiFetch<Redirect>(`/redirects/${id}`),

	create: (body: CreateRedirectBody) =>
		apiFetch<Redirect>("/redirects", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	update: (id: string, body: UpdateRedirectBody) =>
		apiFetch<Redirect>(`/redirects/${id}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/redirects/${id}`, { method: "DELETE" }),
};

// ── Tools ───────────────────────────────────────────────────────────────

export interface ToolStatus {
	running: boolean;
	containerId?: string;
}

export const toolsApi = {
	droneCi: {
		deploy: () =>
			apiFetch<ToolStatus>("/tools/drone-ci/deploy", { method: "POST" }),
		stop: () =>
			apiFetch<ToolStatus>("/tools/drone-ci/stop", { method: "POST" }),
		status: () => apiFetch<ToolStatus>("/tools/drone-ci/status"),
	},
	redisCommander: {
		deploy: () =>
			apiFetch<ToolStatus>("/tools/redis-commander/deploy", { method: "POST" }),
		stop: () =>
			apiFetch<ToolStatus>("/tools/redis-commander/stop", { method: "POST" }),
		status: () => apiFetch<ToolStatus>("/tools/redis-commander/status"),
	},
	adminer: {
		deploy: () =>
			apiFetch<ToolStatus>("/tools/adminer/deploy", { method: "POST" }),
		stop: () =>
			apiFetch<ToolStatus>("/tools/adminer/stop", { method: "POST" }),
		status: () => apiFetch<ToolStatus>("/tools/adminer/status"),
	},
	museum: {
		deploy: () =>
			apiFetch<ToolStatus>("/tools/museum/deploy", { method: "POST" }),
		stop: () =>
			apiFetch<ToolStatus>("/tools/museum/stop", { method: "POST" }),
		status: () => apiFetch<ToolStatus>("/tools/museum/status"),
	},
};
