<script lang="ts">
	import { untrack } from "svelte";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { ListOrdered, RefreshCw } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Label } from "$lib/components/ui/label";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import {
		applicationsApi,
		composeApi,
		deploymentsApi,
		serverSettingsApi,
		serversApi,
		type QueueJob,
	} from "$lib/api/client";

	type Scope = { kind: "application" | "compose"; id: string; name: string };

	let serverFilter = $state("");
	let applicationFilter = $state("");
	let note = $state<string | null>(null);

	const queue = useQuery(
		() =>
			deploymentsApi.queue({
				...(serverFilter ? { server_id: serverFilter } : {}),
				...(applicationFilter ? { application_id: applicationFilter } : {}),
			}),
		5_000,
	);
	const servers = useQuery(() => serversApi.list());
	const applications = useQuery(() => applicationsApi.list());
	const composes = useQuery(() => composeApi.list());

	// A filter change reads the queue again at once; the interval above keeps it fresh after that.
	let firstRead = true;
	$effect(() => {
		void serverFilter;
		void applicationFilter;
		if (firstRead) {
			firstRead = false;
			return;
		}
		untrack(() => void queue.refetch());
	});

	const serverName = $derived(new Map((servers.data ?? []).map((server) => [server.id, server.name])));
	const applicationName = $derived(
		new Map((applications.data ?? []).map((application) => [application.id, application.name])),
	);
	const composeName = $derived(new Map((composes.data ?? []).map((compose) => [compose.id, compose.name])));

	function scopeOf(row: QueueJob): Scope | null {
		if (row.application_id) {
			return {
				kind: "application",
				id: row.application_id,
				name: applicationName.get(row.application_id) ?? row.application_id,
			};
		}
		if (row.compose_id) {
			return {
				kind: "compose",
				id: row.compose_id,
				name: composeName.get(row.compose_id) ?? row.compose_id,
			};
		}
		return null;
	}

	function when(iso: string | null | undefined): string | null {
		if (!iso) return null;
		return new Date(iso).toLocaleString(undefined, {
			month: "short",
			day: "numeric",
			hour: "2-digit",
			minute: "2-digit",
			second: "2-digit",
		});
	}

	const columns: Column<QueueJob>[] = [
		{ label: "Kind", value: (row) => row.kind, class: "font-mono text-xs" },
		{ label: "Status", value: (row) => row.status },
		{
			label: "Server",
			value: (row) => (row.server_id ? (serverName.get(row.server_id) ?? row.server_id) : "the local server"),
		},
		{
			label: "Application or compose",
			value: (row) => {
				const scope = scopeOf(row);
				return scope ? scope.name : null;
			},
		},
		{ label: "Deployment", value: (row) => row.deployment_id, class: "font-mono text-xs" },
		{ label: "Queued at", value: (row) => when(row.created_at) },
		{ label: "Started at", value: (row) => when(row.started_at) },
	];

	const cleanAll = useMutation(() => serverSettingsApi.cleanDeploymentQueue(), {
		onSuccess: (result) => {
			note = `Cancelled ${result.cancelled} queued deployment(s).`;
			void queue.refetch();
		},
		onError: (error) => (note = error),
	});

	const cleanMut = useMutation(
		(scope: Scope) =>
			scope.kind === "application"
				? applicationsApi.cleanQueues(scope.id)
				: composeApi.cleanQueues(scope.id),
		{
			onSuccess: (result, scope) => {
				note = `Cleaned ${result.cleaned} queued deployment(s) of ${scope.name}.`;
				void queue.refetch();
			},
			onError: (error) => (note = error),
		},
	);

	const clearMut = useMutation(
		(scope: Scope) =>
			scope.kind === "application"
				? applicationsApi.clearDeployments(scope.id)
				: composeApi.clearDeployments(scope.id),
		{
			onSuccess: (result, scope) => {
				note = `Cancelled ${result.cancelled} queued job(s) and deleted ${result.deleted} old deployment(s) of ${scope.name}.`;
				void queue.refetch();
			},
			onError: (error) => (note = error),
		},
	);

	const selectClass =
		"dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 h-8 rounded-lg border bg-transparent px-2.5 py-1 text-base outline-none md:text-sm";
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-end sm:justify-between">
				<div class="flex items-center gap-2.5">
					<ListOrdered class="size-5 text-muted-foreground" />
					<div>
						<h1 class="text-3xl font-semibold tracking-tight">Deployment queue</h1>
						<p class="text-sm text-muted-foreground mt-0.5">
							Deployments waiting for a worker, and the ones a worker is running.
						</p>
					</div>
				</div>
				<div class="flex flex-wrap items-center gap-2">
					<Button
						variant="outline"
						size="sm"
						class="gap-2"
						onclick={() => queue.refetch()}
					>
						<RefreshCw class="size-3.5" />
						Refresh
					</Button>
					<Button
						variant="outline"
						size="sm"
						disabled={cleanAll.isPending}
						onclick={() => cleanAll.mutate()}
					>
						{cleanAll.isPending ? "Cleaning…" : "Clean deployment queue"}
					</Button>
				</div>
			</div>

			<div class="flex flex-wrap items-end gap-3">
				<div class="flex flex-col gap-1">
					<Label for="queue-server-filter">Server</Label>
					<select id="queue-server-filter" class={selectClass} bind:value={serverFilter}>
						<option value="">All servers</option>
						{#each servers.data ?? [] as server (server.id)}
							<option value={server.id}>{server.name}</option>
						{/each}
					</select>
				</div>
				<div class="flex flex-col gap-1">
					<Label for="queue-application-filter">Application</Label>
					<select
						id="queue-application-filter"
						class={selectClass}
						bind:value={applicationFilter}
					>
						<option value="">All applications</option>
						{#each applications.data ?? [] as application (application.id)}
							<option value={application.id}>{application.name}</option>
						{/each}
					</select>
				</div>
			</div>

			{#if note}
				<p role="status" class="text-sm text-muted-foreground">{note}</p>
			{/if}

			<ResourceTable
				{columns}
				rows={queue.data}
				loading={queue.isLoading}
				error={queue.error}
				emptyText="No deployment is queued or running."
				onRetry={() => queue.refetch()}
			>
				{#snippet actions(row)}
					{@const scope = scopeOf(row)}
					{#if scope}
						<Button
							variant="outline"
							size="sm"
							disabled={cleanMut.isPending || clearMut.isPending}
							aria-label="Clean queues for {scope.name}"
							onclick={() => cleanMut.mutate(scope)}
						>
							Clean queues
						</Button>
						<Button
							variant="outline"
							size="sm"
							disabled={cleanMut.isPending || clearMut.isPending}
							aria-label="Clear deployments for {scope.name}"
							onclick={() => clearMut.mutate(scope)}
						>
							Clear deployments
						</Button>
					{/if}
				{/snippet}
			</ResourceTable>
		</div>
	</Card>
</div>
