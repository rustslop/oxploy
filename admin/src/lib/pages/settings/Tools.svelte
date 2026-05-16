<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { toolsApi, type ToolStatus } from "$lib/api/client";
	import { Button } from "$lib/components/ui/button";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import { Badge } from "$lib/components/ui/badge";
	import { Wrench, Loader2, Square, Play, CheckCircle2, XCircle } from "lucide-svelte";

	interface ToolInfo {
		name: string;
		description: string;
		image: string;
		port: number;
		statusFetcher: () => Promise<ToolStatus>;
		deployFn: () => Promise<ToolStatus>;
		stopFn: () => Promise<ToolStatus>;
	}

	let toast: { ok: boolean; message: string } | null = $state(null);

	function showToast(ok: boolean, message: string) {
		toast = { ok, message };
	}

	const tools: ToolInfo[] = [
		{
			name: "Drone CI",
			description:
				"Continuous Integration platform. Deploys as drone/drone:2 with Docker socket mount on port 8080.",
			image: "drone/drone:2",
			port: 8080,
			statusFetcher: () => toolsApi.droneCi.status(),
			deployFn: () => toolsApi.droneCi.deploy(),
			stopFn: () => toolsApi.droneCi.stop(),
		},
		{
			name: "Redis Commander",
			description:
				"Web-based Redis management tool. Deploys as rediscommander/redis-commander:latest on port 8081.",
			image: "rediscommander/redis-commander:latest",
			port: 8081,
			statusFetcher: () => toolsApi.redisCommander.status(),
			deployFn: () => toolsApi.redisCommander.deploy(),
			stopFn: () => toolsApi.redisCommander.stop(),
		},
		{
			name: "Adminer",
			description:
				"Database management tool for PostgreSQL, MySQL, and more. Deploys as adminer:latest on port 8082.",
			image: "adminer:latest",
			port: 8082,
			statusFetcher: () => toolsApi.adminer.status(),
			deployFn: () => toolsApi.adminer.deploy(),
			stopFn: () => toolsApi.adminer.stop(),
		},
		{
			name: "Museum",
			description:
				"Docker registry UI. Deploys as registry:2 with volume mount on port 8083.",
			image: "registry:2",
			port: 8083,
			statusFetcher: () => toolsApi.museum.status(),
			deployFn: () => toolsApi.museum.deploy(),
			stopFn: () => toolsApi.museum.stop(),
		},
	];

	// Query status for all tools at once
	const allStatuses = useQuery(async () => {
		const results = await Promise.allSettled(tools.map((t) => t.statusFetcher()));
		return results.map((r, i) => ({
			tool: tools[i].name,
			status: r.status === "fulfilled" ? r.value : { running: false },
		}));
	});

	function getStatus(name: string): ToolStatus | null {
		if (!allStatuses.data) return null;
		const entry = allStatuses.data.find((e) => e.tool === name);
		return entry ? entry.status : null;
	}

	// Per-tool mutations
	function makeDeployMutation(tool: ToolInfo) {
		return useMutation(() => tool.deployFn(), {
			onSuccess: () => {
				showToast(true, `${tool.name} deployed successfully.`);
				allStatuses.refetch();
			},
			onError: (err) => {
				showToast(false, `Failed to deploy ${tool.name}: ${err}`);
			},
		});
	}

	function makeStopMutation(tool: ToolInfo) {
		return useMutation(() => tool.stopFn(), {
			onSuccess: () => {
				showToast(true, `${tool.name} stopped successfully.`);
				allStatuses.refetch();
			},
			onError: (err) => {
				showToast(false, `Failed to stop ${tool.name}: ${err}`);
			},
		});
	}

	const deployMuts = $derived(tools.map(makeDeployMutation));
	const stopMuts = $derived(tools.map(makeStopMutation));
</script>

<svelte:head>
	<title>Tools - Oxploy</title>
</svelte:head>

<div class="flex flex-col gap-6 p-6">
	<div class="flex items-center gap-3">
		<Wrench class="h-6 w-6 text-primary" />
		<div>
			<h1 class="text-2xl font-bold">Tools</h1>
			<p class="text-sm text-muted-foreground">
				Deploy and manage integrated tools as Docker containers.
			</p>
		</div>
	</div>

	{#if toast}
		<div
			class="flex items-center gap-2 rounded-md px-4 py-3 text-sm {toast.ok
				? 'bg-green-500/10 text-green-600'
				: 'bg-destructive/10 text-destructive'}"
			role="alert"
		>
			{#if toast.ok}
				<CheckCircle2 class="h-4 w-4" />
			{:else}
				<XCircle class="h-4 w-4" />
			{/if}
			<span>{toast.message}</span>
		</div>
	{/if}

	<div class="grid grid-cols-1 gap-4 md:grid-cols-2">
		{#each tools as tool, i}
			{@const status = getStatus(tool.name)}
			{@const deployMut = deployMuts[i]}
			{@const stopMut = stopMuts[i]}
			{@const isRunning = status?.running ?? false}
			{@const isPending = deployMut.isPending || stopMut.isPending}

			<Card>
				<CardHeader>
					<div class="flex items-center justify-between">
						<CardTitle class="text-lg">{tool.name}</CardTitle>
						<Badge variant={isRunning ? 'default' : 'secondary'}>
							{#if isRunning}
								Running
							{:else if allStatuses.isLoading}
								Loading...
							{:else}
								Stopped
							{/if}
						</Badge>
					</div>
					<CardDescription>{tool.description}</CardDescription>
				</CardHeader>
				<CardContent>
					<div class="flex flex-col gap-3">
						<div class="text-xs text-muted-foreground">
							<span class="font-medium">Image:</span> {tool.image}
						</div>
						<div class="text-xs text-muted-foreground">
							<span class="font-medium">Port:</span> {tool.port}
						</div>
						<div class="flex gap-2 pt-1">
							{#if isRunning}
								<Button
									variant="destructive"
									size="sm"
									onclick={() => stopMut.mutate()}
									disabled={isPending}
								>
									{#if stopMut.isPending}
										<Loader2 class="mr-2 h-4 w-4 animate-spin" />
									{:else}
										<Square class="mr-2 h-4 w-4" />
									{/if}
									Stop
								</Button>
							{:else}
								<Button
									size="sm"
									onclick={() => deployMut.mutate()}
									disabled={isPending}
								>
									{#if deployMut.isPending}
										<Loader2 class="mr-2 h-4 w-4 animate-spin" />
									{:else}
										<Play class="mr-2 h-4 w-4" />
									{/if}
									Deploy
								</Button>
							{/if}
						</div>
					</div>
				</CardContent>
			</Card>
		{/each}
	</div>
</div>
