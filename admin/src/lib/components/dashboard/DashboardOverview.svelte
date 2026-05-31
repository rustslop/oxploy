<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/home/show-home.tsx (ShowHome)
  //!
  //! Main dashboard overview component displaying:
  //!   - Personalized welcome header
  //!   - Stat cards grid (Projects, Services, Deploys/7d, Status)
  //!   - Recent deployments list with status dots and metadata
  //!   - WelcomePanel when user has no projects (first-time experience)
  //!
  //! Visual parity: matches Dokploy's ShowHome layout exactly:
  //!   - Outer Card: "h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]"
  //!   - Inner container: "rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full"
  //!   - Header row: "flex flex-col gap-6 sm:flex-row sm:items-end sm:justify-between"
  //!   - Stat grid: "grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-4"
  //!   - Deployments table: "rounded-xl border bg-background" with divide-y list
-->
<script lang="ts">
	import { push } from "svelte-spa-router";
	import { ArrowRight, Rocket, Server } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Skeleton } from "$lib/components/ui/skeleton";
	import { useQuery } from "$lib/api/use-query.svelte";
	import {
		projectsApi,
		deploymentsApi,
		applicationsApi,
		composeApi,
		dockerApi,
		monitoringApi,
		usersApi,
		type Deployment,
		type Application,
		type Compose,
		type Project,
	} from "$lib/api/client";
	import StatCard from "./StatCard.svelte";
	import StatusListCard from "./StatusListCard.svelte";
	import WelcomePanel from "./WelcomePanel.svelte";

	export interface DashboardOverviewProps {
		/** Additional CSS class */
		class?: string;
	}

	let { class: className }: DashboardOverviewProps = $props();

	// ── Data fetching (mirrors Dokploy's tRPC queries) ─────────────────
	const userQuery = useQuery(() => usersApi.me());
	const projectsQuery = useQuery(() => projectsApi.list());
	const deploymentsQuery = useQuery(() => deploymentsApi.list(), 10_000);
	const applicationsQuery = useQuery(() => applicationsApi.list());
	const composeQuery = useQuery(() => composeApi.list());
	const containersQuery = useQuery(() => dockerApi.containers(), 15_000);
	const hostStatsQuery = useQuery(() => monitoringApi.hostStats(), 15_000);

	// ── Status dot class map (matches Dokploy exactly) ─────────────────
	const statusDotClass: Record<string, string> = {
		done: "bg-emerald-500",
		running: "bg-amber-500",
		error: "bg-red-500",
		idle: "bg-muted-foreground/40",
	};

	// ── Derived data ───────────────────────────────────────────────────

	let firstName = $derived(
		(userQuery.data as { first_name: string | null } | null)?.first_name?.trim() ?? undefined,
	);

	let projects = $derived(
		(projectsQuery.data as Project[] | null) ?? [],
	);

	let hasProjects = $derived(projects.length > 0);

	let totals = $derived.by(() => {
		const apps = (applicationsQuery.data as Application[] | null) ?? [];
		const composes = (composeQuery.data as Compose[] | null) ?? [];
		const containers = (containersQuery.data as { State: string }[] | null) ?? [];

		const running = containers.filter((c) => c.State === "running").length;
		const errored = (deploymentsQuery.data as Deployment[] | null)?.filter(
			(d) => d.status === "error",
		).length ?? 0;
		const idle = containers.filter((c) => c.State !== "running").length;

		return {
			projects: projects.length,
			applications: apps.length,
			compose: composes.length,
			services: containers.length,
			running,
			error: errored,
			idle,
		};
	});

	let recentDeployments = $derived.by(() => {
		const d = (deploymentsQuery.data as Deployment[] | null) ?? [];
		if (d.length === 0) return [];
		return [...d]
			.sort((a, b) => new Date(b.created_at).getTime() - new Date(a.created_at).getTime())
			.slice(0, 10);
	});

	let deployStats = $derived.by(() => {
		const all = (deploymentsQuery.data as Deployment[] | null) ?? [];
		const now = Date.now();
		const weekMs = 7 * 24 * 60 * 60 * 1000;
		const lastStart = now - weekMs;
		const prevStart = now - 2 * weekMs;

		let lastCount = 0;
		let prevCount = 0;
		for (const d of all) {
			const t = new Date(d.created_at).getTime();
			if (t >= lastStart) lastCount++;
			else if (t >= prevStart) prevCount++;
		}

		let delta: string;
		if (prevCount > 0) {
			const pct = Math.round(((lastCount - prevCount) / prevCount) * 100);
			delta = `${pct >= 0 ? "+" : ""}${pct}% vs prev 7d`;
		} else if (lastCount > 0) {
			delta = "no prior data";
		} else {
			delta = "no activity yet";
		}

		return { value: String(lastCount), delta };
	});

	let host = $derived(hostStatsQuery.data as {
		cpu_percent: number;
		memory_percent: number;
		disk_percent: number;
	} | null);

	let isLoading = $derived(
		projectsQuery.isLoading || deploymentsQuery.isLoading,
	);

	// ── Helpers ─────────────────────────────────────────────────────────

	function formatTimeAgo(dateStr: string): string {
		const now = Date.now();
		const then = new Date(dateStr).getTime();
		const diffMs = now - then;
		const diffMin = Math.floor(diffMs / 60_000);
		const diffHour = Math.floor(diffMin / 60);
		const diffDay = Math.floor(diffHour / 24);

		if (diffMin < 1) return "just now";
		if (diffMin < 60) return `${diffMin} minute${diffMin !== 1 ? "s" : ""} ago`;
		if (diffHour < 24) return `${diffHour} hour${diffHour !== 1 ? "s" : ""} ago`;
		return `${diffDay} day${diffDay !== 1 ? "s" : ""} ago`;
	}
</script>

{#if !hasProjects && !isLoading}
	<WelcomePanel {firstName} />
{:else}
	<div class="w-full">
		<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
			<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
				<!-- Welcome header -->
				<div class="flex flex-col gap-6 sm:flex-row sm:items-end sm:justify-between">
					<h1 class="text-3xl font-semibold tracking-tight">
						{firstName ? `Welcome back, ${firstName}` : "Welcome back"}
					</h1>
					<Button variant="secondary" class="w-fit" onclick={() => push("/dashboard/projects")}>
						Go to projects
						<ArrowRight class="size-4" />
					</Button>
				</div>

				<!-- Stat cards grid -->
				<div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-4">
					<StatCard
						label="Projects"
						value={String(totals.projects)}
						loading={projectsQuery.isLoading}
					/>

					<StatCard
						label="Services"
						value={String(totals.services)}
						delta="{totals.running} running"
						loading={containersQuery.isLoading}
					/>

					<StatCard
						label="Deploys / 7d"
						value={deployStats.value}
						delta={deployStats.delta}
						loading={deploymentsQuery.isLoading}
					/>

					<StatusListCard
						label="Status"
						items={[
							{
								dotClass: "bg-emerald-500",
								label: "running",
								count: totals.running,
							},
							{
								dotClass: "bg-red-500",
								label: "errored",
								count: totals.error,
							},
							{
								dotClass: "bg-muted-foreground/40",
								label: "idle",
								count: totals.idle,
							},
						]}
					/>
				</div>

				<!-- Recent deployments -->
				<div class="rounded-xl border bg-background">
					<div class="flex items-center justify-between px-5 py-4 border-b">
						<div class="flex items-center gap-2">
							<Rocket class="size-4 text-muted-foreground" />
							<h2 class="text-sm font-semibold">Recent deployments</h2>
						</div>
						<button
							class="text-xs text-muted-foreground hover:text-foreground transition-colors"
							onclick={() => push("/dashboard/deployments")}
						>
							view all &rarr;
						</button>
					</div>

					{#if deploymentsQuery.isLoading}
						<div class="flex flex-col divide-y">
							{#each Array(5) as _}
								<div class="flex items-center gap-4 px-5 py-4">
									<Skeleton class="size-2 rounded-full shrink-0" />
									<div class="flex flex-col gap-1 flex-1">
										<Skeleton class="h-4 w-40 rounded" />
										<Skeleton class="h-3 w-24 rounded" />
									</div>
									<Skeleton class="h-3 w-20 rounded hidden sm:block" />
									<Skeleton class="h-3 w-16 rounded hidden md:block" />
								</div>
							{/each}
						</div>
					{:else if recentDeployments.length === 0}
						<div class="min-h-[400px] flex flex-col items-center justify-center gap-3 text-center text-sm text-muted-foreground p-10">
							<Rocket class="size-8 opacity-40" />
							<span>No deployments yet.</span>
						</div>
					{:else}
						<ul class="divide-y">
							{#each recentDeployments as d (d.id)}
								<li>
									<button
										class="flex items-center gap-4 px-5 py-4 hover:bg-muted/40 transition-colors w-full text-left"
										onclick={() => {
											// Navigate to the deployment's service if possible
											if (d.application_id) {
												push(`/dashboard/project/_/environment/_/application/${d.application_id}`);
											} else if (d.compose_id) {
												push(`/dashboard/project/_/environment/_/compose/${d.compose_id}`);
											}
										}}
									>
										<span
											class="size-2 rounded-full shrink-0 {statusDotClass[d.status ?? 'idle'] ?? statusDotClass.idle}"
											aria-hidden="true"
										></span>
										<div class="flex flex-col min-w-0 flex-1">
											<span class="text-sm truncate">{d.title}</span>
											<span class="text-xs text-muted-foreground truncate">
												{d.application_id ?? d.compose_id ?? "-"}
											</span>
										</div>
										<span class="text-xs text-muted-foreground w-36 hidden lg:flex items-center justify-end gap-1.5 truncate">
											<Server class="size-3 shrink-0" />
											<span class="truncate">{d.server_id ?? "Oxploy"}</span>
										</span>
										<span class="text-xs text-muted-foreground w-20 text-right hidden sm:inline">
											{d.status ?? "idle"}
										</span>
										<span class="text-xs text-muted-foreground w-24 text-right hidden md:inline">
											{formatTimeAgo(d.created_at)}
										</span>
										<span class="text-xs text-muted-foreground hover:text-foreground transition-colors">
											logs &rarr;
										</span>
									</button>
								</li>
							{/each}
						</ul>
					{/if}
				</div>
			</div>
		</Card>
	</div>
{/if}
