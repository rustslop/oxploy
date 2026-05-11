<script lang="ts">
	import { push } from "svelte-spa-router";
	import { ArrowRight, Rocket, Server } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";

	// Mock data - will be replaced with real API calls later
	const stats = {
		projects: 3,
		environments: 5,
		applications: 12,
		compose: 4,
		services: 16,
		deployments: 47,
		running: 14,
		error: 2,
		idle: 0,
	};

	const recentDeployments = [
		{ id: "1", name: "web-frontend", project: "main-app", environment: "production", status: "done", server: "default", time: "2 minutes ago" },
		{ id: "2", name: "api-server", project: "main-app", environment: "staging", status: "running", server: "default", time: "15 minutes ago" },
		{ id: "3", name: "worker-queue", project: "background", environment: "production", status: "done", server: "default", time: "1 hour ago" },
		{ id: "4", name: "postgres-db", project: "main-app", environment: "production", status: "done", server: "default", time: "3 hours ago" },
		{ id: "5", name: "redis-cache", project: "infrastructure", environment: "staging", status: "error", server: "default", time: "5 hours ago" },
	];

	const statusDotClass: Record<string, string> = {
		done: "bg-emerald-500",
		running: "bg-amber-500",
		error: "bg-red-500",
		idle: "bg-muted-foreground/40",
	};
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
					<div class="flex flex-col gap-1">
						<span class="text-3xl font-semibold tracking-tight">{stats.projects}</span>
						<span class="text-xs text-muted-foreground">{stats.environments} environments</span>
					</div>
				</div>

				<!-- Services -->
				<div class="rounded-xl border bg-background p-5 min-h-[140px] flex flex-col justify-between">
					<span class="text-xs uppercase tracking-wider text-muted-foreground">
						Services
					</span>
					<div class="flex flex-col gap-1">
						<span class="text-3xl font-semibold tracking-tight">{stats.services}</span>
						<span class="text-xs text-muted-foreground">{stats.applications} apps &middot; {stats.compose} compose</span>
					</div>
				</div>

				<!-- Deployments / 7d -->
				<div class="rounded-xl border bg-background p-5 min-h-[140px] flex flex-col justify-between">
					<span class="text-xs uppercase tracking-wider text-muted-foreground">
						Deploys / 7d
					</span>
					<div class="flex flex-col gap-1">
						<span class="text-3xl font-semibold tracking-tight">{stats.deployments}</span>
						<span class="text-xs text-muted-foreground">+12% vs prev 7d</span>
					</div>
				</div>

				<!-- Status breakdown -->
				<div class="rounded-xl border bg-background p-5 min-h-[140px] flex flex-col gap-3">
					<span class="text-xs uppercase tracking-wider text-muted-foreground">
						Status
					</span>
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
						<li class="flex items-center gap-2.5 text-sm">
							<span class="size-2 rounded-full shrink-0 bg-muted-foreground/40" aria-hidden="true"></span>
							<span class="font-semibold tabular-nums w-8">{stats.idle}</span>
							<span class="text-muted-foreground">idle</span>
						</li>
					</ul>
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
				{#if recentDeployments.length === 0}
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
									onclick={() => {}}
								>
									<span
										class="size-2 rounded-full shrink-0 {statusDotClass[d.status] ?? statusDotClass.idle}"
										aria-hidden="true"
									></span>
									<div class="flex flex-col min-w-0 flex-1">
										<span class="text-sm truncate">{d.name}</span>
										<span class="text-xs text-muted-foreground truncate">
											{d.project} &middot; {d.environment}
										</span>
									</div>
									<span class="text-xs text-muted-foreground w-36 hidden lg:flex items-center justify-end gap-1.5 truncate">
										<Server class="size-3 shrink-0" />
										<span class="truncate">{d.server}</span>
									</span>
									<span class="text-xs text-muted-foreground w-20 text-right hidden sm:inline">
										{d.status}
									</span>
									<span class="text-xs text-muted-foreground w-24 text-right hidden md:inline">
										{d.time}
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
