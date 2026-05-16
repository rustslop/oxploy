import { useQuery } from "$lib/api/use-query.svelte";
import { useMutation } from "$lib/api/use-mutation.svelte";
import { apiFetch, apiFetchList } from "$lib/api/client";

export interface Application {
	id: string;
	name: string;
	environment_id: string;
	source_type: string;
	build_type: string;
	repository?: string;
	branch?: string;
	docker_image?: string;
	internal_port?: number;
	replicas: number;
	is_active: boolean;
	created_at: string;
	updated_at?: string;
}

export function useApplications(environmentId: string) {
	return useQuery<Application[]>(
		() => apiFetchList<Application>(`/environments/${environmentId}/applications`),
		30000,
	);
}

export function useApplication(id: string) {
	return useQuery<Application>(
		() => apiFetch<Application>(`/applications/${id}`),
	);
}

export function useDeployApplication() {
	return useMutation<{ application_id: string }, { deployment_id: string }>(
		(vars) => apiFetch("/deployments", {
			method: "POST",
			body: JSON.stringify(vars),
		}),
	);
}

export function useDeleteApplication() {
	return useMutation<string, void>(
		(id) => apiFetch(`/applications/${id}`, { method: "DELETE" }),
	);
}

export function useUpdateApplication() {
	return useMutation<{ id: string; [key: string]: unknown }, Application>(
		(vars) => apiFetch(`/applications/${vars.id}`, {
			method: "PATCH",
			body: JSON.stringify(vars),
		}),
	);
}
