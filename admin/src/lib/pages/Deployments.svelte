<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { Rocket, Filter, AlertCircle } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import {
		DropdownMenu,
		DropdownMenuTrigger,
		DropdownMenuContent,
		DropdownMenuItem,
	} from "$lib/components/ui/dropdown-menu";
	import { deploymentsApi, type Deployment } from "$lib/api/client";
	import DataTable from "$lib/components/DataTable.svelte";
	import type { ColumnDef } from "@tanstack/svelte-table";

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

	const deployments = useQuery(() => deploymentsApi.list());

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

	const columns = $derived<ColumnDef<any, Deployment>[]>([
		{
			accessorKey: "title",
			header: "Name",
		},
		{
			accessorKey: "application_id",
			header: "Application",
			cell: ({ row }: any) => row.original.application_id ?? row.original.compose_id ?? "-",
		},
		{
			accessorKey: "status",
			header: "Status",
			cell: ({ row }: any) => {
				const status = row.original.status ?? "idle";
				return status.charAt(0).toUpperCase() + status.slice(1);
			},
		},
		{
			accessorKey: "started_at",
			header: "Started",
			cell: ({ row }: any) => formatTime(row.original.started_at),
		},
		{
			id: "duration",
			header: "Duration",
			cell: ({ row }: any) => formatDuration(row.original.started_at, row.original.finished_at),
		},
	]);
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

			{#if deployments.error}
				<div class="min-h-[400px] flex flex-col items-center justify-center gap-3 text-center text-sm text-muted-foreground p-10">
					<AlertCircle class="size-8 text-red-500 opacity-60" />
					<span>Failed to load deployments.</span>
				</div>
			{:else}
				<DataTable
					{columns}
					data={filteredDeployments}
					searchKeys={["title"]}
					pageSize={10}
					searchable
					searchPlaceholder="Search deployments..."
					loading={deployments.isLoading}
					emptyMessage={statusFilter === "all"
						? "No deployments yet."
						: `No ${statusFilter} deployments found.`}
				/>
			{/if}

		</div>
	</Card>
</div>
