<script lang="ts">
	import { push } from "svelte-spa-router";
	import { ArrowRight, Rocket, Server } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Skeleton } from "$lib/components/ui/skeleton";
	import { Input } from "$lib/components/ui/input";
	import { deploymentsApi, projectsApi, monitoringApi, dockerApi, onboardingApi, environmentsApi, applicationsApi } from "$lib/api/client";
	import { useMutation as useM } from "$lib/api/use-mutation.svelte";
	import { CheckCircle2 } from "lucide-svelte";
	import { useQuery } from "$lib/api/use-query.svelte";

	const projects = useQuery(() => projectsApi.list());
	const containers = useQuery(() => dockerApi.containers(), 15_000);
	const deployments = useQuery(() => deploymentsApi.list(), 15_000);
	const hostStats = useQuery(() => monitoringApi.hostStats(), 15_000);

	// plan task 6 — onboarding (status/complete + first project + nginx quickstart)
	const onboarding = useQuery(() => onboardingApi.status());
	const onboardProjects = useQuery(() => projectsApi.list());
	let firstEnvId = $state<string | null>(null);
	$effect(() => {
		const first = onboardProjects.data?.[0];
		if (first && !firstEnvId) {
			void environmentsApi.list(first.id).then((envs) => {
				firstEnvId = envs[0]?.id ?? null;
			}).catch(() => (firstEnvId = null));
		}
	});
	let newProjectName = $state("");
	const createProjectMut = useM(
		() => projectsApi.create({ name: newProjectName.trim() }),
		{
			onSuccess: () => {
				newProjectName = "";
				onboardProjects.refetch();
			},
		},
	);
	const quickstartMut = useM(
		() => applicationsApi.nginxQuickstart(firstEnvId ?? ""),
		{ onSuccess: () => deployments.refetch() },
	);
	const completeMut = useM(
		() => onboardingApi.complete(),
		{ onSuccess: () => onboarding.refetch() },
	);

	let stats = $derived.by(() => {
		const p = projects.data;
		const c = containers.data;
		const d = deployments.data;

		const errored = d?.filter((dep) => dep.status === "error").length ?? 0;

		return {
			projects: p?.length ?? 0,
			services: c?.length ?? 0,
			deployments: d?.length ?? 0,
			running: c?.filter((x) => x.State === "running").length ?? 0,
			error: errored,
		};
	});

	let recentDeployments = $derived.by(() => {
		const d = deployments.data;
		if (!d) return [];
		return [...d]
			.sort((a, b) => new Date(b.created_at).getTime() - new Date(a.created_at).getTime())
			.slice(0, 5);
	});

	let host = $derived(hostStats.data);

	const statusDotClass: Record<string, string> = {
		done: "bg-emerald-500",
		running: "bg-amber-500",
		error: "bg-red-500",
		idle: "bg-muted-foreground/40",
	};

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

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-6 sm:flex-row sm:items-end sm:justify-between">
				<h1 class="text-3xl font-semibold tracking-tight">
					Welcome back
				</h1>
				<Button variant="secondary" class="w-fit" onclick={() => push("/dashboard/projects")}>
					Go to projects
					<ArrowRight class="size-4" />
				</Button>
			</div>

			{#if onboarding.data && !onboarding.data.completed}
				<div class="rounded-xl border bg-muted/30 p-5 flex flex-col gap-4">
					<div class="flex items-center justify-between">
						<h2 class="text-sm font-semibold flex items-center gap-2">
							<Rocket class="size-4 text-muted-foreground" />
							Get started with Oxploy
						</h2>
						<Button variant="ghost" size="sm" onclick={() => completeMut.mutate(undefined)} disabled={completeMut.isPending}>
							<CheckCircle2 class="size-4" />
							{completeMut.isPending ? "Completing..." : "Skip onboarding"}
						</Button>
					</div>
					<div class="flex flex-col sm:flex-row gap-3 sm:items-end">
						<div class="flex flex-col gap-1.5 flex-1 max-w-xs">
							<span class="text-xs text-muted-foreground">1. Create your first project</span>
							<Input placeholder="my-project" bind:value={newProjectName} aria-label="New project name" />
						</div>
						<Button size="sm" onclick={() => createProjectMut.mutate(undefined)} disabled={!newProjectName.trim() || createProjectMut.isPending}>
							{createProjectMut.isPending ? "Creating..." : "Create project"}
						</Button>
						<div class="flex flex-col gap-1.5">
							<span class="text-xs text-muted-foreground">2. Deploy a welcome nginx app</span>
							<Button variant="outline" size="sm" onclick={() => quickstartMut.mutate(undefined)} disabled={!firstEnvId || quickstartMut.isPending}>
								{quickstartMut.isPending ? "Deploying..." : firstEnvId ? "Deploy nginx quickstart" : "Needs a project with an environment"}
							</Button>
						</div>
					</div>
					{#if createProjectMut.error}
						<p class="text-xs text-destructive">{createProjectMut.error}</p>
					{/if}
					{#if quickstartMut.error}
						<p class="text-xs text-destructive">{quickstartMut.error}</p>
					{/if}
				</div>
			{/if}

			<div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-4">
				<!-- Projects -->
				<div class="rounded-xl border bg-background p-5 min-h-[140px] flex flex-col justify-between">
					<span class="text-xs uppercase tracking-wider text-muted-foreground">
						Projects
					</span>
					{#if projects.isLoading}
						<Skeleton class="h-8 w-16 rounded" />
					{:else}
						<div class="flex flex-col gap-1">
							<span class="text-3xl font-semibold tracking-tight">{stats.projects}</span>
						</div>
					{/if}
				</div>

				<!-- Services (containers) -->
				<div class="rounded-xl border bg-background p-5 min-h-[140px] flex flex-col justify-between">
					<span class="text-xs uppercase tracking-wider text-muted-foreground">
						Services
					</span>
					{#if containers.isLoading}
						<Skeleton class="h-8 w-16 rounded" />
					{:else}
						<div class="flex flex-col gap-1">
							<span class="text-3xl font-semibold tracking-tight">{stats.services}</span>
							<span class="text-xs text-muted-foreground">{stats.running} running</span>
						</div>
					{/if}
				</div>

				<!-- Deployments -->
				<div class="rounded-xl border bg-background p-5 min-h-[140px] flex flex-col justify-between">
					<span class="text-xs uppercase tracking-wider text-muted-foreground">
						Deployments
					</span>
					{#if deployments.isLoading}
						<Skeleton class="h-8 w-16 rounded" />
					{:else}
						<div class="flex flex-col gap-1">
							<span class="text-3xl font-semibold tracking-tight">{stats.deployments}</span>
							<span class="text-xs text-muted-foreground">{stats.error} errored</span>
						</div>
					{/if}
				</div>

				<!-- Host stats -->
				<div class="rounded-xl border bg-background p-5 min-h-[140px] flex flex-col gap-3">
					<span class="text-xs uppercase tracking-wider text-muted-foreground">
						System
					</span>
					{#if hostStats.isLoading}
						<div class="flex flex-col gap-2">
							<Skeleton class="h-4 w-24 rounded" />
							<Skeleton class="h-4 w-24 rounded" />
						</div>
					{:else if host}
						<ul class="flex flex-col gap-1.5">
							<li class="flex items-center gap-2.5 text-sm">
								<span class="size-2 rounded-full shrink-0 bg-blue-500" aria-hidden="true"></span>
								<span class="font-semibold tabular-nums w-12">{host.cpu_percent.toFixed(1)}%</span>
								<span class="text-muted-foreground">CPU</span>
							</li>
							<li class="flex items-center gap-2.5 text-sm">
								<span class="size-2 rounded-full shrink-0 bg-purple-500" aria-hidden="true"></span>
								<span class="font-semibold tabular-nums w-12">{host.memory_percent.toFixed(1)}%</span>
								<span class="text-muted-foreground">RAM</span>
							</li>
							<li class="flex items-center gap-2.5 text-sm">
								<span class="size-2 rounded-full shrink-0 bg-amber-500" aria-hidden="true"></span>
								<span class="font-semibold tabular-nums w-12">{host.disk_percent.toFixed(1)}%</span>
								<span class="text-muted-foreground">Disk</span>
							</li>
						</ul>
					{/if}
				</div>
			</div>

			<!-- Recent Deployments -->
			<div class="rounded-xl border bg-background">
				<div class="flex items-center justify-between px-5 py-4 border-b">
					<div class="flex items-center gap-2">
						<Rocket class="size-4 text-muted-foreground" />
						<h2 class="text-sm font-semibold">Recent deployments</h2>
					</div>
					<a
						href="/dashboard/deployments"
						onclick={(e) => { e.preventDefault(); push("/dashboard/deployments"); }}
						class="text-xs text-muted-foreground hover:text-foreground transition-colors"
					>
						view all &rarr;
					</a>
				</div>
				{#if deployments.isLoading}
					<div class="flex flex-col gap-0 divide-y">
						{#each Array(5) as _}
							<div class="flex items-center gap-4 px-5 py-4">
								<Skeleton class="size-3 rounded-full" />
								<Skeleton class="h-4 w-40 rounded" />
								<Skeleton class="h-4 w-24 rounded" />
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
									onclick={() => push("/dashboard/deployments")}
								>
									<span
										class="size-2 rounded-full shrink-0 {statusDotClass[d.status ?? "idle"] ?? statusDotClass.idle}"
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
										<span class="truncate">{d.server_id ?? "-"}</span>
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
