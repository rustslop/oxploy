import { useQuery } from "$lib/api/use-query.svelte";
import { useMutation } from "$lib/api/use-mutation.svelte";
import {
	apiFetch,
	apiFetchList,
	previewDeploymentApi,
	type PreviewDeployment,
} from "$lib/api/client";

// ── Types ────────────────────────────────────────────────────────────

/** Preview deployment settings stored on the application */
export interface PreviewSettings {
	preview_env: string | null;
	preview_build_args: string | null;
	preview_build_secrets: string | null;
	preview_wildcard: string | null;
	preview_port: number | null;
	preview_labels: string[];
	preview_limit: number | null;
	preview_https: boolean;
	preview_path: string | null;
	preview_certificate_type: "letsencrypt" | "none" | "custom" | null;
	preview_custom_cert_resolver: string | null;
	preview_require_collaborator_permissions: boolean;
	is_preview_deployments_active: boolean;
}

// ── Query Hooks ──────────────────────────────────────────────────────

/** Fetch all preview deployments for an application (polls every 2s) */
export function usePreviewDeployments(applicationId: string) {
	return useQuery<PreviewDeployment[]>(
		() => previewDeploymentApi.listByApp(applicationId),
		2000,
	);
}

/** Fetch a single preview deployment */
export function usePreviewDeployment(previewDeploymentId: string) {
	return useQuery<PreviewDeployment>(
		() => previewDeploymentApi.get(previewDeploymentId),
	);
}

// ── Mutation Hooks ───────────────────────────────────────────────────

/** Delete a preview deployment */
export function useDeletePreviewDeployment() {
	return useMutation<string, { ok: boolean }>((id) =>
		previewDeploymentApi.delete(id),
	);
}

/** Redeploy / rebuild a preview deployment */
export function useRedeployPreviewDeployment() {
	return useMutation<string, { ok: boolean }>((id) =>
		previewDeploymentApi.redeploy(id),
	);
}

/** Update preview settings on the application */
export function useUpdatePreviewSettings() {
	return useMutation<
		{ application_id: string; [key: string]: unknown },
		{ ok: boolean }
	>((vars) =>
		apiFetch(`/applications/${vars.application_id}`, {
			method: "PATCH",
			body: JSON.stringify(vars),
		}),
	);
}

/** Enable or disable preview deployments for an application */
export function useTogglePreviewDeployments() {
	return useMutation<
		{ application_id: string; is_preview_deployments_active: boolean },
		{ ok: boolean }
	>((vars) =>
		apiFetch(`/applications/${vars.application_id}`, {
			method: "PATCH",
			body: JSON.stringify(vars),
		}),
	);
}
