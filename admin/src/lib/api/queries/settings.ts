import { useQuery } from "$lib/api/use-query.svelte";
import { useMutation } from "$lib/api/use-mutation.svelte";
import { apiFetch, apiFetchList } from "$lib/api/client";

export interface Settings {
	id: string;
	key: string;
	value: string;
}

export function useSettings() {
	return useQuery<Settings[]>(
		() => apiFetchList<Settings>("/settings"),
	);
}

export function useCertificates() {
	return useQuery<unknown[]>(
		() => apiFetchList("/certificates"),
	);
}

export function useRegistries() {
	return useQuery<unknown[]>(
		() => apiFetchList("/registries"),
	);
}

export function useSSHKeys() {
	return useQuery<unknown[]>(
		() => apiFetchList("/ssh-keys"),
	);
}

export function useNotifications() {
	return useQuery<unknown[]>(
		() => apiFetchList("/notifications"),
	);
}

export function useGitProviders() {
	return useQuery<unknown[]>(
		() => apiFetchList("/git-providers"),
	);
}

export function useDestinations() {
	return useQuery<unknown[]>(
		() => apiFetchList("/destinations"),
	);
}

export function useUpdateSettings() {
	return useMutation<Record<string, string>, void>(
		(vars) => apiFetch("/settings", {
			method: "PATCH",
			body: JSON.stringify(vars),
		}),
	);
}
