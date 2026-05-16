import { useQuery } from "$lib/api/use-query.svelte";
import { apiFetch, apiFetchList } from "$lib/api/client";

export interface Deployment {
	id: string;
	application_id?: string;
	compose_id?: string;
	status: string;
	image?: string;
	log_path?: string;
	created_at: string;
	finished_at?: string;
}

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
