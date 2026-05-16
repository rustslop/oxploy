import { useQuery } from "$lib/api/use-query.svelte";
import { useMutation } from "$lib/api/use-mutation.svelte";
import { apiFetch, apiFetchList } from "$lib/api/client";

export interface Server {
	id: string;
	name: string;
	ip_address: string;
	port: number;
	username: string;
	ssh_key_id?: string;
	status: string;
	server_type: string;
	created_at: string;
}

export function useServers() {
	return useQuery<Server[]>(
		() => apiFetchList<Server>("/servers"),
		30000,
	);
}

export function useServer(id: string) {
	return useQuery<Server>(
		() => apiFetch<Server>(`/servers/${id}`),
	);
}

export function useCreateServer() {
	return useMutation<Omit<Server, "id" | "created_at">, Server>(
		(vars) => apiFetch("/servers", {
			method: "POST",
			body: JSON.stringify(vars),
		}),
	);
}

export function useDeleteServer() {
	return useMutation<string, void>(
		(id) => apiFetch(`/servers/${id}`, { method: "DELETE" }),
	);
}

export function useTestServerConnection() {
	return useMutation<string, { success: boolean; message: string }>(
		(id) => apiFetch(`/servers/${id}/test`, { method: "POST" }),
	);
}
