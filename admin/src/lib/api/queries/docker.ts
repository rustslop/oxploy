import { useQuery } from "$lib/api/use-query.svelte";
import { useMutation } from "$lib/api/use-mutation.svelte";
import { apiFetch, apiFetchList } from "$lib/api/client";
import type { DockerDiskUsageItem } from "$lib/api/client";

export interface Container {
	id: string;
	name: string;
	image: string;
	status: string;
	state: string;
	created: string;
	ports?: string;
	labels?: Record<string, string>;
}

export function useContainers() {
	return useQuery<Container[]>(
		() => apiFetchList<Container>("/docker/containers"),
		10000,
	);
}

export function useContainerLogs(containerId: string, tail = 100) {
	return useQuery<string>(
		() => apiFetch<string>(`/docker/containers/${containerId}/logs?tail=${tail}`),
		5000,
	);
}

export function useSwarmServices() {
	return useQuery<unknown[]>(
		() => apiFetchList("/docker/swarm/services"),
		15000,
	);
}

// ── Docker Cleanup ──────────────────────────────────────────────────

export function useDockerDiskUsage(serverId?: string) {
	return useQuery<DockerDiskUsageItem[]>(
		() => {
			const params = serverId ? `?server_id=${serverId}` : "";
			return apiFetch<DockerDiskUsageItem[]>(`/docker/disk-usage${params}`);
		},
	);
}

export function useCleanUnusedImages(serverId?: string) {
	return useMutation<void, { ok: boolean }>(
		() => apiFetch<{ ok: boolean }>("/docker/cleanup/images", {
			method: "POST",
			body: JSON.stringify({ server_id: serverId }),
		}),
	);
}

export function useCleanUnusedVolumes(serverId?: string) {
	return useMutation<void, { ok: boolean }>(
		() => apiFetch<{ ok: boolean }>("/docker/cleanup/volumes", {
			method: "POST",
			body: JSON.stringify({ server_id: serverId }),
		}),
	);
}

export function useCleanStoppedContainers(serverId?: string) {
	return useMutation<void, { ok: boolean }>(
		() => apiFetch<{ ok: boolean }>("/docker/cleanup/containers", {
			method: "POST",
			body: JSON.stringify({ server_id: serverId }),
		}),
	);
}

export function useCleanDockerBuilder(serverId?: string) {
	return useMutation<void, { ok: boolean }>(
		() => apiFetch<{ ok: boolean }>("/docker/cleanup/builder", {
			method: "POST",
			body: JSON.stringify({ server_id: serverId }),
		}),
	);
}

export function useCleanMonitoring() {
	return useMutation<void, { ok: boolean }>(
		() => apiFetch<{ ok: boolean }>("/docker/cleanup/monitoring", { method: "POST" }),
	);
}

export function useCleanAll(serverId?: string) {
	return useMutation<void, { ok: boolean }>(
		() => apiFetch<{ ok: boolean }>("/docker/cleanup/all", {
			method: "POST",
			body: JSON.stringify({ server_id: serverId }),
		}),
	);
}

export function useCleanPatchRepos(serverId?: string) {
	return useMutation<void, { ok: boolean }>(
		() => apiFetch<{ ok: boolean }>("/docker/cleanup/patch-repos", {
			method: "POST",
			body: JSON.stringify({ server_id: serverId }),
		}),
	);
}

// ── Container Lifecycle ──────────────────────────────────────────────

export function useRestartContainer() {
	return useMutation<{ container_id: string; server_id?: string }, void>(
		(vars) => apiFetch(`/docker/containers/${vars.container_id}/restart`, {
			method: "POST",
			body: JSON.stringify({ server_id: vars.server_id }),
		}),
	);
}

export function useStartContainer() {
	return useMutation<{ container_id: string; server_id?: string }, void>(
		(vars) => apiFetch(`/docker/containers/${vars.container_id}/start`, {
			method: "POST",
			body: JSON.stringify({ server_id: vars.server_id }),
		}),
	);
}

export function useStopContainer() {
	return useMutation<{ container_id: string; server_id?: string }, void>(
		(vars) => apiFetch(`/docker/containers/${vars.container_id}/stop`, {
			method: "POST",
			body: JSON.stringify({ server_id: vars.server_id }),
		}),
	);
}

export function useKillContainer() {
	return useMutation<{ container_id: string; server_id?: string }, void>(
		(vars) => apiFetch(`/docker/containers/${vars.container_id}/kill`, {
			method: "POST",
			body: JSON.stringify({ server_id: vars.server_id }),
		}),
	);
}

export function useUpdateDockerCleanup() {
	return useMutation<{ enableDockerCleanup: boolean; serverId?: string }, void>(
		(vars) => apiFetch("/settings/docker-cleanup", {
			method: "PATCH",
			body: JSON.stringify(vars),
		}),
	);
}
