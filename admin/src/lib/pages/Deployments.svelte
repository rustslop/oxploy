<script lang="ts">
	import { createQuery } from "@tanstack/svelte-query";
	import { Rocket, Filter, Clock, AlertCircle, CheckCircle2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Skeleton } from "$lib/components/ui/skeleton";
	import {
		DropdownMenu,
		DropdownMenuTrigger,
		DropdownMenuContent,
		DropdownMenuItem,
	} from "$lib/components/ui/dropdown-menu";
	import { deploymentsApi, type Deployment } from "$lib/api/client";

	type StatusFilter = "all" | "running" | "done" | "error";

	const statusOptions: { value: StatusFilter; label: string }[] = [
		{ value: "all", label: "All" },
		{ value: "running", label: "Running" },
		{ value: "done", label: "Done" },
		{ value: "error", label: "Error" },
	];

	let statusFilter = $state<StatusFilter>("all");

	const statusDotClass: Record<string, string> = {
		running: "bg-amber-500",
		done: "bg-emerald-500",
		error: "bg-red-500",
		idle: "bg-muted-foreground/40",
	};

	const statusBadgeClass: Record<string, string> = {
		running: "bg-amber-500/10 text-amber-600 dark:text-amber-400",
		done: "bg-emerald-500/10 text-emerald-600 dark:text-emerald-400",
		error: "bg-red-500/10 text-red-600 dark:text-red-400",
		idle: "bg-muted text-muted-foreground",
	};

	const statusIcon: Record<string, typeof Rocket> = {
		running: Clock,
		done: CheckCircle2,
		error: AlertCircle,
	};

	const deployments = createQuery(() => ({
		queryKey: ["deployments"],
		queryFn: () => deploymentsApi.list(),
	}));

	let filteredDeployments = $derived.by(() => {
		const data = deployments.data;
		if (!data) return [];
		if (statusFilter === "all") return data;
		return data.filter((d: Deployment) => d.status === statusFilter);
	});

	function formatDuration(startedAt: string | null, finishedAt: string | null): string {
		if (!startedAt) return "-";
		const start = new Date(startedAt).getTime();
		const end = finishedAt ? new Date(finishedAt).getTime() : Date.now();
		const diffMs = end - start;

		if (diffMs < 0) return "-";

		const seconds = Math.floor(diffMs / 1000);
		const minutes = Math.floor(seconds / 60);
		const hours = Math.floor(minutes / 60);

		if (hours > 0) return `${hours}h ${minutes % 60}m`;
		if (minutes > 0) return `${minutes}m ${seconds % 60}s`;
		return `${seconds}s`;
	}

	function formatTime(dateStr: string | null): string {
		if (!dateStr) return "-";
		const date = new Date(dateStr);
		return date.toLocaleString(undefined, {
			month: "short",
			day: "numeric",
			hour: "2-digit",
			minute: "2-digit",
		});
	}

	function setFilter(value: StatusFilter) {
		statusFilter = value;
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">

			<!-- Header -->
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<div class="flex items-center gap-2.5">
					<Rocket class="size-5 text-muted-foreground" />
					<h1 class="text-3xl font-semibold tracking-tight">Deployments</h1>
				</div>

				<DropdownMenu>
					<DropdownMenuTrigger>
						<Button variant="outline" size="sm" class="gap-2">
							<Filter class="size-3.5" />
							{statusOptions.find((o) => o.value === statusFilter)?.label ?? "All"}
						</Button>
					</DropdownMenuTrigger>
					<DropdownMenuContent align="end">
						{#each statusOptions as option}
							<DropdownMenuItem
								onclick={() => setFilter(option.value)}
								class={statusFilter === option.value ? "bg-accent" : ""}
							>
								<span class="flex items-center gap-2">
									{#if option.value !== "all"}
										<span class="size-2 rounded-full {statusDotClass[option.value] ?? statusDotClass.idle}" aria-hidden="true"></span>
									{/if}
									{option.label}
								</span>
							</DropdownMenuItem>
						{/each}
					</DropdownMenuContent>
				</DropdownMenu>
			</div>

			<!-- Table -->
			{#if deployments.isLoading}
				<div class="rounded-xl border bg-background flex flex-col">
					<div class="grid grid-cols-[auto_1fr_1fr_120px_140px_100px] gap-4 px-5 py-3 border-b text-xs text-muted-foreground font-medium">
						<span></span>
						<span>Name</span>
						<span class="hidden sm:block">Application</span>
						<span>Status</span>
						<span class="hidden md:block">Started</span>
						<span class="hidden lg:block text-right">Duration</span>
					</div>
					{#each Array(6) as _}
						<div class="grid grid-cols-[auto_1fr_1fr_120px_140px_100px] gap-4 px-5 py-4 items-center">
							<Skeleton class="size-3 rounded-full" />
							<Skeleton class="h-4 w-40 rounded" />
							<Skeleton class="h-4 w-28 rounded hidden sm:block" />
							<Skeleton class="h-5 w-16 rounded-full" />
							<Skeleton class="h-4 w-24 rounded hidden md:block" />
							<Skeleton class="h-4 w-14 rounded hidden lg:block ml-auto" />
						</div>
					{/each}
				</div>
			{:else if deployments.isError}
				<div class="min-h-[400px] flex flex-col items-center justify-center gap-3 text-center text-sm text-muted-foreground p-10">
					<AlertCircle class="size-8 text-red-500 opacity-60" />
					<span>Failed to load deployments.</span>
				</div>
			{:else if filteredDeployments.length === 0}
				<div class="min-h-[400px] flex flex-col items-center justify-center gap-3 text-center text-sm text-muted-foreground p-10">
					<Rocket class="size-8 opacity-40" />
					<span>
						{statusFilter === "all"
							? "No deployments yet."
							: `No ${statusFilter} deployments found.`}
					</span>
				</div>
			{:else}
				<div class="rounded-xl border bg-background overflow-hidden">
					<!-- Table header -->
					<div class="grid grid-cols-[auto_1fr_1fr_120px_140px_100px] gap-4 px-5 py-3 border-b text-xs text-muted-foreground font-medium uppercase tracking-wider">
						<span class="w-3"></span>
						<span>Name</span>
						<span class="hidden sm:block">Application</span>
						<span>Status</span>
						<span class="hidden md:block">Started</span>
						<span class="hidden lg:block text-right">Duration</span>
					</div>

					<!-- Table rows -->
					{#each filteredDeployments as deployment (deployment.deploymentId)}
						{@const status = deployment.status ?? "idle"}
						{@const StatusIcon = statusIcon[status]}
						<div class="grid grid-cols-[auto_1fr_1fr_120px_140px_100px] gap-4 px-5 py-3.5 items-center border-b last:border-b-0 hover:bg-muted/40 transition-colors">
							<!-- Status dot -->
							<span
								class="size-2.5 rounded-full shrink-0 {statusDotClass[status] ?? statusDotClass.idle}"
								aria-hidden="true"
							></span>

							<!-- Name -->
							<div class="flex flex-col min-w-0">
								<span class="text-sm font-medium truncate">{deployment.title}</span>
								{#if deployment.isPreviewDeployment}
									<span class="text-[10px] text-muted-foreground uppercase tracking-wider">Preview</span>
								{/if}
							</div>

							<!-- Application (compose or app id) -->
							<span class="text-sm text-muted-foreground truncate hidden sm:block">
								{deployment.applicationId ?? deployment.composeId ?? "-"}
							</span>

							<!-- Status badge -->
							<span>
								<span class="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-xs font-medium {statusBadgeClass[status] ?? statusBadgeClass.idle}">
									{#if StatusIcon}
										<StatusIcon class="size-3" />
									{/if}
									{status}
								</span>
							</span>

							<!-- Started -->
							<span class="text-xs text-muted-foreground hidden md:block">
								{formatTime(deployment.startedAt)}
							</span>

							<!-- Duration -->
							<span class="text-xs text-muted-foreground tabular-nums hidden lg:block text-right">
								{formatDuration(deployment.startedAt, deployment.finishedAt)}
							</span>
						</div>
					{/each}
				</div>
			{/if}

		</div>
	</Card>
</div>
