import { useQuery } from "$lib/api/use-query.svelte";
import { useMutation } from "$lib/api/use-mutation.svelte";
import { apiFetch, apiFetchList } from "$lib/api/client";

export interface Database {
	id: string;
	name: string;
	type: string;
	environment_id: string;
	image: string;
	port: number;
	internal_port?: number;
	database: string;
	username: string;
	password?: string;
	replicas: number;
	created_at: string;
}

export function useDatabases(environmentId: string) {
	return useQuery<Database[]>(
		() => apiFetchList<Database>(`/environments/${environmentId}/databases`),
	);
}

export function useDatabase(id: string) {
	return useQuery<Database>(
		() => apiFetch<Database>(`/databases/${id}`),
	);
}

export function useDeployDatabase() {
	return useMutation<{ database_id: string }, { deployment_id: string }>(
		(vars) => apiFetch("/deployments/database", {
			method: "POST",
			body: JSON.stringify(vars),
		}),
	);
}

export function useDatabaseBackups(databaseId: string) {
	return useQuery<unknown[]>(
		() => apiFetchList(`/databases/${databaseId}/backups`),
		60000,
	);
}
