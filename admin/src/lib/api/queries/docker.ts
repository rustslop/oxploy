import { useQuery } from "$lib/api/use-query.svelte";
import { apiFetch, apiFetchList } from "$lib/api/client";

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
