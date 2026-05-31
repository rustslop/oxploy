import { useQuery } from "$lib/api/use-query.svelte";
import { apiFetch, apiFetchList } from "$lib/api/client";
import type { Deployment } from "$lib/api/client";

export type { Deployment };
export type { DeploymentRollback } from "$lib/api/client";

export function useDeployments(applicationId?: string) {
	const path = applicationId
		? `/deployments?application_id=${applicationId}`
		: "/deployments";
	return useQuery<Deployment[]>(
		() => apiFetchList<Deployment>(path),
		10000,
	);
}

export function useDeployment(id: string) {
	return useQuery<Deployment>(
		() => apiFetch<Deployment>(`/deployments/${id}`),
		5000,
	);
}

export function useDeploymentQueue() {
	return useQuery<Deployment[]>(
		() => apiFetchList<Deployment>("/deployments/queue"),
		5000,
	);
}
