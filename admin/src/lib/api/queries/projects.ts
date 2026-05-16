import { useQuery } from "$lib/api/use-query.svelte";
import { useMutation } from "$lib/api/use-mutation.svelte";
import { apiFetch, apiFetchList } from "$lib/api/client";

export interface Project {
	id: string;
	name: string;
	description?: string;
	created_at: string;
}

export interface Environment {
	id: string;
	name: string;
	project_id: string;
	created_at: string;
}

export function useProjects() {
	return useQuery<Project[]>(
		() => apiFetchList<Project>("/projects"),
	);
}

export function useProject(id: string) {
	return useQuery<Project>(
		() => apiFetch<Project>(`/projects/${id}`),
	);
}

export function useEnvironments(projectId: string) {
	return useQuery<Environment[]>(
		() => apiFetchList<Environment>(`/projects/${projectId}/environments`),
	);
}

export function useCreateProject() {
	return useMutation<{ name: string; description?: string }, Project>(
		(vars) => apiFetch("/projects", {
			method: "POST",
			body: JSON.stringify(vars),
		}),
	);
}

export function useDeleteProject() {
	return useMutation<string, void>(
		(id) => apiFetch(`/projects/${id}`, { method: "DELETE" }),
	);
}
