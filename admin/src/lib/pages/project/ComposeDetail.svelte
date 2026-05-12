<script lang="ts">
	import { push } from "svelte-spa-router";
	import { createMutation } from "@tanstack/svelte-query";
	import { useQuery } from "$lib/api/use-query.svelte";
	import {
		ArrowLeft,
		Play,
		Square,
		Trash2,
		CircuitBoard,
		Save,
	} from "lucide-svelte";
	import {
		Card,
		CardHeader,
		CardTitle,
		CardContent,
	} from "$lib/components/ui/card";
	import { Button } from "$lib/components/ui/button";
	import { Badge } from "$lib/components/ui/badge";
	import { Textarea } from "$lib/components/ui/textarea";
	import { Tabs as TabsPrimitive } from "bits-ui";
	import {
		Dialog,
		DialogContent,
		DialogHeader,
		DialogTitle,
		DialogFooter,
		DialogDescription,
	} from "$lib/components/ui/dialog";
	import {
		DropdownMenu,
		DropdownMenuContent,
		DropdownMenuItem,
		DropdownMenuTrigger,
		DropdownMenuSeparator,
	} from "$lib/components/ui/dropdown-menu";
	import {
		composeApi,
		deploymentsApi,
		type Compose,
		type Deployment,
	} from "$lib/api/client";

	let { params }: { params: { projectId: string; envId: string; serviceId: string } } = $props();
	const projectId = $derived(params.projectId);
	const envId = $derived(params.envId);
	const serviceId = $derived(params.serviceId);

	let activeTab = $state("general");
	let showDelete = $state(false);
	let editContent = $state("");

	const composeQuery = useQuery(() => composeApi.get(serviceId));
	const deploymentsQuery = useQuery(() => deploymentsApi.listByCompose(serviceId));

	const compose = $derived(composeQuery.data as Compose | null);
	const deployments = $derived((deploymentsQuery.data as Deployment[] | null) || []);

	const deployMut = createMutation({
		mutationFn: () => composeApi.deploy(serviceId),
		onSuccess: () => {
			composeQuery.refetch();
			deploymentsQuery.refetch();
		},
	});

	const stopMut = createMutation({
		mutationFn: () => composeApi.stop(serviceId),
		onSuccess: () => {
			composeQuery.refetch();
		},
	});

	const startMut = createMutation({
		mutationFn: () => composeApi.start(serviceId),
		onSuccess: () => {
			composeQuery.refetch();
		},
	});

	const deleteMut = createMutation({
		mutationFn: () => composeApi.delete(serviceId),
		onSuccess: () => {
			push(`/dashboard/project/${projectId}/environment/${envId}`);
		},
	});

	const updateMut = createMutation({
		mutationFn: () => composeApi.update(serviceId, { compose_content: editContent }),
		onSuccess: () => {
			composeQuery.refetch();
		},
	});

	function statusColor(status: string): string {
		switch (status) {
			case "running":
				return "bg-green-500";
			case "idle":
				return "bg-yellow-500";
			case "error":
				return "bg-red-500";
			default:
				return "bg-gray-400";
		}
	}

	function formatDate(dateStr: string | null): string {
		if (!dateStr) return "-";
		try {
			return new Date(dateStr).toLocaleString();
		} catch {
			return dateStr;
		}
	}
</script>

<div class="flex flex-col gap-6">
	<!-- Header -->
	<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
		<div class="flex items-center gap-3">
			<Button
				variant="ghost"
				size="icon"
				onclick={() => push(`/dashboard/project/${projectId}/environment/${envId}`)}
			>
				<ArrowLeft class="size-4" />
			</Button>
			<div class="flex items-center gap-3">
				<CircuitBoard class="size-5 text-muted-foreground" />
				<div>
					<h1 class="text-2xl font-bold tracking-tight">{compose?.name || "Loading..."}</h1>
					{#if compose?.description}
						<p class="text-sm text-muted-foreground">{compose.description}</p>
					{/if}
				</div>
			</div>
		</div>
		<div class="flex items-center gap-2">
			<Badge variant="outline" class="font-mono text-xs">
				{compose?.compose_status || "unknown"}
			</Badge>
			<Button
				size="sm"
				variant="outline"
				onclick={() => $deployMut.mutate()}
				disabled="{$deployMut.isPending}"
			>
				<Play class="mr-1 size-3" />
				Deploy
			</Button>
			<DropdownMenu>
				<DropdownMenuTrigger>
					<Button size="sm" variant="outline">Actions</Button>
				</DropdownMenuTrigger>
				<DropdownMenuContent align="end">
					<DropdownMenuItem onclick={() => $startMut.mutate()} disabled="{$startMut.isPending}">
						<Play class="mr-2 size-4" />
						Start
					</DropdownMenuItem>
					<DropdownMenuItem onclick={() => $stopMut.mutate()} disabled="{$stopMut.isPending}">
						<Square class="mr-2 size-4" />
						Stop
					</DropdownMenuItem>
					<DropdownMenuSeparator />
					<DropdownMenuItem class="text-destructive" onclick={() => (showDelete = true)}>
						<Trash2 class="mr-2 size-4" />
						Delete
					</DropdownMenuItem>
				</DropdownMenuContent>
			</DropdownMenu>
		</div>
	</div>

	<!-- Tabs -->
	<TabsPrimitive.Root bind:value="{activeTab}">
		<TabsPrimitive.List class="inline-flex h-9 items-center justify-center rounded-lg bg-muted p-1 text-muted-foreground">
			<TabsPrimitive.Trigger value="general" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">General</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="compose" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Compose File</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="deployments" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Deployments</TabsPrimitive.Trigger>
		</TabsPrimitive.List>

		<TabsPrimitive.Content value="general" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<Card>
				<CardHeader>
					<CardTitle class="text-base">Service Info</CardTitle>
				</CardHeader>
				<CardContent class="space-y-3">
					<div class="flex justify-between text-sm">
						<span class="text-muted-foreground">Status</span>
						<div class="flex items-center gap-1.5">
							<span class="size-2 rounded-full {statusColor(compose?.compose_status || '')}"></span>
							<span>{compose?.compose_status || "unknown"}</span>
						</div>
					</div>
					<div class="flex justify-between text-sm">
						<span class="text-muted-foreground">Source Type</span>
						<Badge variant="secondary">{compose?.compose_source_type || "-"}</Badge>
					</div>
					<div class="flex justify-between text-sm">
						<span class="text-muted-foreground">Created</span>
						<span>{formatDate(compose?.created_at || null)}</span>
					</div>
				</CardContent>
			</Card>
		</TabsPrimitive.Content>

		<TabsPrimitive.Content value="compose" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<Card>
				<CardHeader class="flex flex-row items-center justify-between">
					<CardTitle class="text-base">Docker Compose File</CardTitle>
					<Button
						size="sm"
						onclick={() => $updateMut.mutate()}
						disabled="{$updateMut.isPending}"
					>
						<Save class="mr-2 size-4" />
						{$updateMut.isPending ? "Saving..." : "Save"}
					</Button>
				</CardHeader>
				<CardContent>
					<Textarea
						bind:value="{editContent}"
						rows="{16}"
						class="font-mono text-sm"
						placeholder='version: "3.8"\nservices:\n  web:\n    image: nginx'
					/>
				</CardContent>
			</Card>
		</TabsPrimitive.Content>

		<TabsPrimitive.Content value="deployments" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<Card>
				<CardHeader>
					<CardTitle class="text-base">Deployment History</CardTitle>
				</CardHeader>
				<CardContent>
					{#if deployments.length === 0}
						<p class="text-sm text-muted-foreground text-center py-8">
							No deployments yet. Click "Deploy" to create your first deployment.
						</p>
					{:else}
						<div class="space-y-3">
							{#each deployments as dep (dep.id)}
								<div class="flex items-center justify-between rounded-lg border p-4">
									<div>
										<p class="text-sm font-medium">{dep.title}</p>
										<p class="text-xs text-muted-foreground">{formatDate(dep.created_at)}</p>
									</div>
									<Badge variant="secondary">{dep.status || "pending"}</Badge>
								</div>
							{/each}
						</div>
					{/if}
				</CardContent>
			</Card>
		</TabsPrimitive.Content>
	</TabsPrimitive.Root>
</div>

<!-- Delete Confirmation -->
<Dialog bind:open="{showDelete}">
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Delete Compose</DialogTitle>
			<DialogDescription>
				Are you sure you want to delete <strong>{compose?.name}</strong>?
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<Button variant="outline" onclick={() => (showDelete = false)}>Cancel</Button>
			<Button variant="destructive" onclick={() => $deleteMut.mutate()} disabled="{$deleteMut.isPending}">
				{$deleteMut.isPending ? "Deleting..." : "Delete"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
