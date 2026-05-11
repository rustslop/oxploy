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
	twoFactorRedirect?: boolean;
}

export interface Challenge2FARequest {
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

	challenge2FABackup: (body: { code: string }) =>
		apiFetch<void>("/auth/challenge-2fa/backup", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	register: (body: RegisterRequest) =>
		apiFetch<void>("/auth/register", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	logout: () =>
		apiFetch<void>("/auth/logout", { method: "POST" }),
};

// ── Projects ──────────────────────────────────────────────────────────

export interface Project {
	projectId: string;
	name: string;
	description: string | null;
	createdAt: string;
	organizationId: string;
	env: string;
}

export const projectsApi = {
	list: () => apiFetch<Project[]>("/projects"),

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
	environmentId: string;
	name: string;
	description: string | null;
	createdAt: string;
	env: string;
	projectId: string;
	isDefault: boolean;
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
	applicationId: string;
	name: string;
	appName: string;
	description: string | null;
	applicationStatus: string;
	buildType: string;
	sourceType: string;
	environmentId: string;
	createdAt: string;
}

export const applicationsApi = {
	listByEnv: (envId: string) =>
		apiFetch<Application[]>(`/environments/${envId}/applications`),

	get: (id: string) => apiFetch<Application>(`/applications/${id}`),
};

// ── Deployments ───────────────────────────────────────────────────────

export interface Deployment {
	deploymentId: string;
	title: string;
	description: string | null;
	status: string | null;
	logPath: string;
	applicationId: string | null;
	composeId: string | null;
	serverId: string | null;
	isPreviewDeployment: boolean | null;
	createdAt: string;
	startedAt: string | null;
	finishedAt: string | null;
	errorMessage: string | null;
}

export const deploymentsApi = {
	list: () => apiFetch<Deployment[]>("/deployments"),

	get: (id: string) => apiFetch<Deployment>(`/deployments/${id}`),
};

// ── Servers ───────────────────────────────────────────────────────────

export interface Server {
	serverId: string;
	name: string;
	description: string | null;
	ipAddress: string;
	port: number;
	username: string;
	appName: string;
	serverStatus: string;
	serverType: string;
	organizationId: string;
	createdAt: string;
}

export const serversApi = {
	list: () => apiFetch<Server[]>("/servers"),

	get: (id: string) => apiFetch<Server>(`/servers/${id}`),

	create: (body: {
		name: string;
		ipAddress: string;
		port: number;
		username: string;
		appName: string;
		organizationId: string;
	}) =>
		apiFetch<Server>("/servers", {
			method: "POST",
			body: JSON.stringify(body),
		}),

	delete: (id: string) =>
		apiFetchRaw(`/servers/${id}`, { method: "DELETE" }),
};

// ── Compose ───────────────────────────────────────────────────────────

export interface Compose {
	composeId: string;
	name: string;
	appName: string;
	description: string | null;
	composeStatus: string;
	composeType: string;
	environmentId: string;
	createdAt: string;
}

export const composeApi = {
	get: (id: string) => apiFetch<Compose>(`/compose/${id}`),
};

// ── Schedules ─────────────────────────────────────────────────────────

export interface Schedule {
	scheduleId: string;
	name: string;
	description: string | null;
	cronExpression: string;
	scheduleType: string;
	command: string;
	enabled: boolean;
	createdAt: string;
}

export const schedulesApi = {
	list: () => apiFetch<Schedule[]>("/schedules"),
};

// ── User / Profile ────────────────────────────────────────────────────

export interface User {
	id: string;
	email: string;
	firstName: string;
	lastName: string;
	role: string;
	createdAt: string;
	twoFactorEnabled: boolean;
	image: string | null;
}

export const usersApi = {
	me: () => apiFetch<User>("/users/me"),

	list: () => apiFetch<User[]>("/users"),

	updateProfile: (body: { firstName?: string; lastName?: string; email?: string }) =>
		apiFetch<User>("/users/profile", {
			method: "PATCH",
			body: JSON.stringify(body),
		}),
};

// ── Notifications ─────────────────────────────────────────────────────

export interface Notification {
	notificationId: string;
	name: string;
	notificationType: string;
	appDeploy: boolean;
	appBuildError: boolean;
	databaseBackup: boolean;
	volumeBackup: boolean;
	createdAt: string;
}

export const notificationsApi = {
	list: () => apiFetch<Notification[]>("/notifications"),
};

// ── Registry ──────────────────────────────────────────────────────────

export interface Registry {
	registryId: string;
	registryName: string;
	imagePrefix: string | null;
	username: string;
	registryUrl: string;
	registryType: string;
	organizationId: string;
	createdAt: string;
}

export const registryApi = {
	list: () => apiFetch<Registry[]>("/registry"),
};

// ── SSH Keys ──────────────────────────────────────────────────────────

export interface SshKey {
	sshKeyId: string;
	name: string;
	description: string | null;
	createdAt: string;
	lastUsedAt: string | null;
}

export const sshKeysApi = {
	list: () => apiFetch<SshKey[]>("/ssh-keys"),
};

// ── Monitoring ────────────────────────────────────────────────────────

export interface ServerStats {
	cpuPercent: number;
	memoryPercent: number;
	diskPercent: number;
	uptimeSeconds: number;
	totalMemoryMb: number;
	usedMemoryMb: number;
	totalDiskGb: number;
	usedDiskGb: number;
}

export const monitoringApi = {
	hostStats: () => apiFetch<ServerStats>("/monitoring/host"),

	containerStats: () =>
		apiFetch<Array<{ containerId: string; name: string; cpuPercent: number; memoryUsageMb: number }>>(
			"/monitoring/containers",
		),
};

// ── Docker ──────────────────────────────────────────────────────────────

export interface DockerContainer {
	containerId: string;
	name: string;
	image: string;
	status: string;
	cpuPercent: number;
	memoryUsageMb: number;
	ports: string;
	createdAt: string;
}

export interface DockerImage {
	imageId: string;
	repository: string;
	tag: string;
	size: string;
	createdAt: string;
}

export interface DockerNetwork {
	networkId: string;
	name: string;
	driver: string;
	scope: string;
	attachable: boolean;
}

export interface DockerVolume {
	volumeId: string;
	name: string;
	driver: string;
	mountpoint: string;
	size: string;
}

export const dockerApi = {
	containers: () => apiFetch<DockerContainer[]>("/docker/containers"),
	images: () => apiFetch<DockerImage[]>("/docker/images"),
	networks: () => apiFetch<DockerNetwork[]>("/docker/networks"),
	volumes: () => apiFetch<DockerVolume[]>("/docker/volumes"),
};
