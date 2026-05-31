import { useQuery } from "$lib/api/use-query.svelte";
import { useMutation } from "$lib/api/use-mutation.svelte";
import { apiFetch, apiFetchList } from "$lib/api/client";

// ── Types ─────────────────────────────────────────────────────────────

export interface Compose {
	id: string;
	name: string;
	app_name: string;
	description: string | null;
	environment_id: string;
	server_id: string | null;
	compose_file: string;
	compose_type: "docker-compose" | "stack";
	compose_status: string;
	source_type: "github" | "gitlab" | "bitbucket" | "gitea" | "git" | "raw";
	auto_deploy: boolean;
	command: string | null;
	suffix: string;
	randomize: boolean;
	isolated_deployment: boolean;
	repository?: string;
	branch?: string;
	compose_path: string;
	created_at: string;
	updated_at?: string;
}

export interface ComposeContainer {
	container_id: string;
	name: string;
	state: string;
	status: string;
	image?: string;
}

export interface UpdateComposeRequest {
	compose_id: string;
	name?: string;
	description?: string;
	compose_file?: string;
	compose_path?: string;
	source_type?: string;
	auto_deploy?: boolean;
	command?: string;
	suffix?: string;
	randomize?: boolean;
	isolated_deployment?: boolean;
}

// ── Queries ───────────────────────────────────────────────────────────

export function useCompose(composeId: string) {
	return useQuery<Compose>(
		() => apiFetch<Compose>(`/composes/${composeId}`),
	);
}

export function useComposes(environmentId: string) {
	return useQuery<Compose[]>(
		() => apiFetchList<Compose>(`/environments/${environmentId}/composes`),
		30000,
	);
}

export function useComposeContainers(appName: string, appType: "docker-compose" | "stack", serverId?: string) {
	return useQuery<ComposeContainer[]>(
		() => {
			const params = new URLSearchParams({ app_name: appName, app_type: appType });
			if (serverId) params.set("server_id", serverId);
			return apiFetchList<ComposeContainer>(`/docker/containers/match?${params}`);
		},
		15000,
	);
}

export function useConvertedCompose(composeId: string) {
	return useQuery<string>(
		() => apiFetch<string>(`/composes/${composeId}/converted`),
	);
}

export function useDefaultCommand(composeId: string) {
	return useQuery<string>(
		() => apiFetch<string>(`/composes/${composeId}/default-command`),
	);
}

// ── Mutations ─────────────────────────────────────────────────────────

export function useUpdateCompose() {
	return useMutation<UpdateComposeRequest, Compose>(
		(vars) => apiFetch(`/composes/${vars.compose_id}`, {
			method: "PATCH",
			body: JSON.stringify(vars),
		}),
	);
}

export function useDeployCompose() {
	return useMutation<{ compose_id: string }, { deployment_id: string }>(
		(vars) => apiFetch("/deployments", {
			method: "POST",
			body: JSON.stringify({ ...vars, type: "compose" }),
		}),
	);
}

export function useRedeployCompose() {
	return useMutation<{ compose_id: string }, void>(
		(vars) => apiFetch(`/composes/${vars.compose_id}/redeploy`, {
			method: "POST",
		}),
	);
}

export function useStartCompose() {
	return useMutation<{ compose_id: string }, void>(
		(vars) => apiFetch(`/composes/${vars.compose_id}/start`, {
			method: "POST",
		}),
	);
}

export function useStopCompose() {
	return useMutation<{ compose_id: string }, void>(
		(vars) => apiFetch(`/composes/${vars.compose_id}/stop`, {
			method: "POST",
		}),
	);
}

export function useDeleteCompose() {
	return useMutation<{ compose_id: string; delete_volumes?: boolean }, void>(
		(vars) => apiFetch(`/composes/${vars.compose_id}`, {
			method: "DELETE",
			body: JSON.stringify({ delete_volumes: vars.delete_volumes }),
		}),
	);
}

export function useRandomizeCompose() {
	return useMutation<{ compose_id: string; suffix: string }, string>(
		(vars) => apiFetch(`/composes/${vars.compose_id}/randomize`, {
			method: "POST",
			body: JSON.stringify(vars),
		}),
	);
}

export function useIsolatedDeployment() {
	return useMutation<{ compose_id: string; suffix: string }, string>(
		(vars) => apiFetch(`/composes/${vars.compose_id}/isolated-deployment`, {
			method: "POST",
			body: JSON.stringify(vars),
		}),
	);
}

export function useFetchSourceType() {
	return useMutation<{ compose_id: string }, void>(
		(vars) => apiFetch(`/composes/${vars.compose_id}/fetch-source`, {
			method: "POST",
		}),
	);
}
