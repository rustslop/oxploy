import { useQuery } from "$lib/api/use-query.svelte";
import { useMutation } from "$lib/api/use-mutation.svelte";
import { apiFetch, apiFetchList } from "$lib/api/client";

export interface User {
	id: string;
	email: string;
	first_name: string;
	last_name: string;
	role: string;
	is_registered: boolean;
	two_factor_enabled: boolean;
	created_at: string;
}

export function useUsers() {
	return useQuery<User[]>(
		() => apiFetchList<User>("/users"),
	);
}

export function useUser(id: string) {
	return useQuery<User>(
		() => apiFetch<User>(`/users/${id}`),
	);
}

export function useDeleteUser() {
	return useMutation<string, void>(
		(id) => apiFetch(`/users/${id}`, { method: "DELETE" }),
	);
}

export function useInviteUser() {
	return useMutation<{ email: string; role: string }, void>(
		(vars) => apiFetch("/users/invite", {
			method: "POST",
			body: JSON.stringify(vars),
		}),
	);
}
