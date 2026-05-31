import { useQuery } from "$lib/api/use-query.svelte";
import { useMutation } from "$lib/api/use-mutation.svelte";
import { apiFetch, apiFetchList } from "$lib/api/client";

export interface Application {
	id: string;
	name: string;
	app_name: string;
	description: string | null;
	environment_id: string;
	server_id: string | null;
	source_type: string;
	build_type: string;
	application_status: string;
	auto_deploy: boolean;
	clean_cache: boolean;
	repository?: string;
	branch?: string;
	docker_image?: string;
	internal_port?: number;
	replicas: number;
	is_active: boolean;
	icon: string | null;
	refresh_token: string | null;
	health_check_swarm: HealthCheckSwarm | null;
	created_at: string;
	updated_at?: string;
}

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
