/**
 * Dashboard query hooks.
 * Maps to: dokploy/apps/dokploy/components/dashboard/home/show-home.tsx
 * (api.project.homeStats, api.deployment.allCentralized, api.user.get)
 */
import { useQuery } from "$lib/api/use-query.svelte";
import { apiFetch, apiFetchList } from "$lib/api/client";
import type { Deployment, Application, Compose } from "$lib/api/client";

// ── Types ──────────────────────────────────────────────────────────

export interface HomeStats {
	projects: number;
	environments: number;
	applications: number;
	compose: number;
	databases: number;
	services: number;
	status: {
		running: number;
		error: number;
		idle: number;
	};
}

export interface DeploymentWithService extends Deployment {
	application?: Application & {
		environment?: {
			name: string;
			environmentId: string;
			project: { name: string; projectId: string };
		};
		server?: { name: string };
	};
	compose?: Compose & {
		environment?: {
			name: string;
			environmentId: string;
			project: { name: string; projectId: string };
		};
		server?: { name: string };
	};
	server?: { name: string };
}

// ── Query hooks ────────────────────────────────────────────────────

export function useHomeStats() {
	return useQuery<HomeStats>(
		() => apiFetch<HomeStats>("/dashboard/home-stats"),
		15_000,
	);
}

export function useCentralizedDeployments() {
	return useQuery<DeploymentWithService[]>(
		() => apiFetchList<DeploymentWithService>("/deployments/centralized"),
		10_000,
	);
}
