<script lang="ts">
	import { push } from "svelte-spa-router";
	import { createQuery } from "@tanstack/svelte-query";
	import { ArrowRight, Rocket, Server } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Skeleton } from "$lib/components/ui/skeleton";
	import { deploymentsApi, projectsApi, monitoringApi } from "$lib/api/client";

	const projects = createQuery(() => ({
		queryKey: ["projects"],
		queryFn: () => projectsApi.list(),
	}));

	const deployments = createQuery(() => ({
		queryKey: ["deployments"],
		queryFn: () => deploymentsApi.list(),
		refetchInterval: 15_000,
	}));

	const containerStats = createQuery(() => ({
		queryKey: ["monitoring", "containers"],
		queryFn: () => monitoringApi.containerStats(),
		refetchInterval: 15_000,
	}));

	let stats = $derived.by(() => {
		const p = projects.data;
		const d = deployments.data;
		const c = containerStats.data;

		const running = c?.filter((s) => s.cpuPercent > 0).length ?? 0;
		const errored = d?.filter((dep) => dep.status === "error").length ?? 0;

		return {
			projects: p?.length ?? 0,
			services: c?.length ?? 0,
			deployments: d?.length ?? 0,
			running,
			error: errored,
		};
	});

	let recentDeployments = $derived.by(() => {
		const d = deployments.data;
		if (!d) return [];
		return [...d]
			.sort((a, b) => new Date(b.createdAt).getTime() - new Date(a.createdAt).getTime())
			.slice(0, 5);
	});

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
					{#if containerStats.isLoading}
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

				<!-- Status breakdown -->
				<div class="rounded-xl border bg-background p-5 min-h-[140px] flex flex-col gap-3">
					<span class="text-xs uppercase tracking-wider text-muted-foreground">
						Status
					</span>
					{#if deployments.isLoading && containerStats.isLoading}
						<div class="flex flex-col gap-2">
							<Skeleton class="h-4 w-24 rounded" />
							<Skeleton class="h-4 w-24 rounded" />
						</div>
					{:else}
						<ul class="flex flex-col gap-1.5">
							<li class="flex items-center gap-2.5 text-sm">
								<span class="size-2 rounded-full shrink-0 bg-emerald-500" aria-hidden="true"></span>
								<span class="font-semibold tabular-nums w-8">{stats.running}</span>
								<span class="text-muted-foreground">running</span>
							</li>
							<li class="flex items-center gap-2.5 text-sm">
								<span class="size-2 rounded-full shrink-0 bg-red-500" aria-hidden="true"></span>
								<span class="font-semibold tabular-nums w-8">{stats.error}</span>
								<span class="text-muted-foreground">errored</span>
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
						{#each recentDeployments as d (d.deploymentId)}
							<li>
								<button
									class="flex items-center gap-4 px-5 py-4 hover:bg-muted/40 transition-colors w-full text-left"
									onclick={() => {}}
								>
									<span
										class="size-2 rounded-full shrink-0 {statusDotClass[d.status ?? "idle"] ?? statusDotClass.idle}"
										aria-hidden="true"
									></span>
									<div class="flex flex-col min-w-0 flex-1">
										<span class="text-sm truncate">{d.title}</span>
										<span class="text-xs text-muted-foreground truncate">
											{d.applicationId ?? d.composeId ?? "-"}
										</span>
									</div>
									<span class="text-xs text-muted-foreground w-36 hidden lg:flex items-center justify-end gap-1.5 truncate">
										<Server class="size-3 shrink-0" />
										<span class="truncate">{d.serverId ?? "-"}</span>
									</span>
									<span class="text-xs text-muted-foreground w-20 text-right hidden sm:inline">
										{d.status ?? "idle"}
									</span>
									<span class="text-xs text-muted-foreground w-24 text-right hidden md:inline">
										{formatTimeAgo(d.createdAt)}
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
