<script lang="ts">
	import { push } from "svelte-spa-router";
	import { createMutation, useQueryClient } from "@tanstack/svelte-query";
	import { useQuery } from "$lib/api/use-query.svelte";
	import {
		Plus,
		Search,
		Folder,
		CircuitBoard,
		MoreVertical,
		Trash2,
		Globe,
		ChevronDown,
		ArrowLeft,
	} from "lucide-svelte";
	import {
		Card,
		CardHeader,
		CardTitle,
		CardDescription,
		CardFooter,
	} from "$lib/components/ui/card";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import { Badge } from "$lib/components/ui/badge";
	import {
		DropdownMenu,
		DropdownMenuContent,
		DropdownMenuItem,
		DropdownMenuTrigger,
		DropdownMenuSeparator,
	} from "$lib/components/ui/dropdown-menu";
	import {
		Dialog,
		DialogContent,
		DialogHeader,
		DialogTitle,
		DialogFooter,
		DialogDescription,
	} from "$lib/components/ui/dialog";
	import { Label } from "$lib/components/ui/label";
	import { Textarea } from "$lib/components/ui/textarea";
	import {
		environmentsApi,
		applicationsApi,
		composeApi,
		projectsApi,
		type Application,
		type Compose,
		type Project,
		type Environment,
	} from "$lib/api/client";

	let { params }: { params: { projectId: string; envId: string } } = $props();
	const projectId = $derived(params.projectId);
	const envId = $derived(params.envId);

	const queryClient = useQueryClient();

	let search = $state("");
	let showCreateApp = $state(false);
	let showCreateCompose = $state(false);
	let showDeleteDialog = $state(false);
	let deleteTarget = $state<{ id: string; type: "application" | "compose"; name: string } | null>(null);

	// Form state
	let newAppName = $state("");
	let newAppDesc = $state("");
	let newAppNameError = $state("");
	let newComposeName = $state("");
	let newComposeDesc = $state("");
	let newComposeContent = $state("");

	const projectQuery = useQuery(() => projectsApi.get(projectId));
	const envQuery = useQuery(() => environmentsApi.list(projectId));
	const appsQuery = useQuery(() => applicationsApi.listByEnv(envId));
	const composeQuery = useQuery(() => composeApi.listByEnv(envId));

	const deleteMut = createMutation({
		mutationFn: async (t: { id: string; type: "application" | "compose" }) => {
			if (t.type === "application") return applicationsApi.delete(t.id);
			return composeApi.delete(t.id);
		},
		onSuccess: () => {
			appsQuery.refetch();
			composeQuery.refetch();
			showDeleteDialog = false;
			deleteTarget = null;
		},
	});

	const createAppMut = createMutation({
		mutationFn: () =>
			applicationsApi.create({
				name: newAppName,
				project_id: projectId,
				description: newAppDesc || undefined,
			}),
		onSuccess: () => {
			appsQuery.refetch();
			showCreateApp = false;
			newAppName = "";
			newAppDesc = "";
			newAppNameError = "";
		},
	});

	const createComposeMut = createMutation({
		mutationFn: () =>
			composeApi.create({
				name: newComposeName,
				project_id: envId,
				description: newComposeDesc || undefined,
				compose_content: newComposeContent || undefined,
			}),
		onSuccess: () => {
			composeQuery.refetch();
			showCreateCompose = false;
			newComposeName = "";
			newComposeDesc = "";
			newComposeContent = "";
		},
	});

	type Service = {
		id: string;
		name: string;
		description: string | null;
		type: "application" | "compose";
		status: string;
		created_at: string;
	};

	let services = $derived.by(() => {
		const apps: Service[] = ((appsQuery.data as Application[] | null) || []).map((a) => ({
			id: a.id,
			name: a.name,
			description: a.description,
			type: "application" as const,
			status: a.application_status,
			created_at: a.created_at,
		}));
		const composes: Service[] = ((composeQuery.data as Compose[] | null) || []).map((c) => ({
			id: c.id,
			name: c.name,
			description: c.description,
			type: "compose" as const,
			status: c.compose_status,
			created_at: c.created_at,
		}));
		return [...apps, ...composes].sort(
			(a, b) => new Date(b.created_at).getTime() - new Date(a.created_at).getTime(),
		);
	});

	let filtered = $derived(
		search
			? services.filter(
					(s) =>
						s.name.toLowerCase().includes(search.toLowerCase()) ||
						(s.description || "").toLowerCase().includes(search.toLowerCase()),
				)
			: services,
	);

	const project = $derived(projectQuery.data as Project | null);
	const env = $derived(
		((envQuery.data as Environment[] | null) || []).find((e) => e.id === envId),
	);

	function statusColor(status: string): string {
		switch (status) {
			case "running":
				return "bg-green-500";
			case "idle":
				return "bg-yellow-500";
			case "error":
				return "bg-red-500";
			case "done":
				return "bg-blue-500";
			default:
				return "bg-gray-400";
		}
	}

	function statusLabel(status: string): string {
		if (!status) return "Idle";
		return status.charAt(0).toUpperCase() + status.slice(1);
	}

	function navigateToService(service: Service) {
		push(
			`/dashboard/project/${projectId}/environment/${envId}/${service.type}/${service.id}`,
		);
	}

	function formatDate(dateStr: string): string {
		try {
			return new Date(dateStr).toLocaleDateString();
		} catch {
			return dateStr;
		}
	}

	function resetCreateApp() {
		newAppName = "";
		newAppDesc = "";
		newAppNameError = "";
	}

	function resetCreateCompose() {
		newComposeName = "";
		newComposeDesc = "";
		newComposeContent = "";
	}
</script>

<div class="flex flex-col gap-6">
	<!-- Header -->
	<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
		<div class="flex items-center gap-3">
			<Button variant="ghost" size="icon" onclick={() => push("/dashboard/projects")}>
				<ArrowLeft class="size-4" />
			</Button>
			<div>
				<h1 class="text-2xl font-bold tracking-tight">{project?.name || "Project"}</h1>
				<p class="text-sm text-muted-foreground">
					{env?.name || "Environment"} / Services
				</p>
			</div>
		</div>

		<DropdownMenu>
			<DropdownMenuTrigger>
				<Button>
					<Plus class="mr-2 size-4" />
					Create Service
					<ChevronDown class="ml-2 size-4" />
				</Button>
			</DropdownMenuTrigger>
			<DropdownMenuContent align="end" class="w-[200px]">
				<DropdownMenuItem onclick={() => { resetCreateApp(); showCreateApp = true; }}>
					<Globe class="mr-2 size-4" />
					Application
				</DropdownMenuItem>
				<DropdownMenuItem onclick={() => { resetCreateCompose(); showCreateCompose = true; }}>
					<CircuitBoard class="mr-2 size-4" />
					Compose
				</DropdownMenuItem>
			</DropdownMenuContent>
		</DropdownMenu>
	</div>

	<!-- Search -->
	<div class="flex items-center gap-4">
		<div class="relative flex-1 max-w-sm">
			<Search class="absolute left-3 top-1/2 -translate-y-1/2 size-4 text-muted-foreground" />
			<Input
				placeholder="Search services..."
				class="pl-9"
				bind:value={search}
			/>
		</div>
		<span class="text-sm text-muted-foreground">
			{filtered.length} service{filtered.length !== 1 ? "s" : ""}
		</span>
	</div>

	<!-- Services Grid -->
	{#if appsQuery.isLoading && composeQuery.isLoading}
		<div class="grid grid-cols-1 lg:grid-cols-2 xl:grid-cols-3 gap-5">
			{#each Array(3) as _}
				<Card>
					<CardHeader>
						<div class="h-5 w-32 animate-pulse rounded bg-muted"></div>
						<div class="h-4 w-48 animate-pulse rounded bg-muted"></div>
					</CardHeader>
				</Card>
			{/each}
		</div>
	{:else if filtered.length === 0}
		<div class="flex flex-col items-center justify-center py-16 text-center">
			<Folder class="size-12 text-muted-foreground mb-4" />
			<h3 class="text-lg font-semibold">No services yet</h3>
			<p class="text-sm text-muted-foreground mt-1">
				Create your first service to get started.
			</p>
			<Button class="mt-4" onclick={() => { resetCreateApp(); showCreateApp = true; }}>
				<Plus class="mr-2 size-4" />
				Create Application
			</Button>
		</div>
	{:else}
		<div class="grid grid-cols-1 lg:grid-cols-2 xl:grid-cols-3 gap-5">
			{#each filtered as service (service.id)}
				<Card
					class="group relative cursor-pointer bg-transparent transition-colors hover:bg-border"
					onclick={() => navigateToService(service)}
				>
					<CardHeader class="flex flex-row items-start justify-between space-y-0">
						<div class="flex items-start gap-3 flex-1 min-w-0">
							<div class="mt-0.5">
								{#if service.type === "application"}
									<Globe class="size-5 text-muted-foreground" />
								{:else}
									<CircuitBoard class="size-5 text-muted-foreground" />
								{/if}
							</div>
							<div class="flex-1 min-w-0">
								<CardTitle class="text-base truncate">{service.name}</CardTitle>
								{#if service.description}
									<CardDescription class="mt-1 truncate">{service.description}</CardDescription>
								{/if}
							</div>
						</div>
						<div class="flex items-center gap-2 ml-2">
							<span class="flex items-center gap-1.5">
								<span class="size-2 rounded-full {statusColor(service.status)}"></span>
								<span class="text-xs text-muted-foreground">{statusLabel(service.status)}</span>
							</span>
							<DropdownMenu>
								<DropdownMenuTrigger onclick={(e) => e.stopPropagation()}>
									<Button
										variant="ghost"
										size="icon"
										class="size-8 opacity-0 group-hover:opacity-100 transition-opacity"
									>
										<MoreVertical class="size-4" />
									</Button>
								</DropdownMenuTrigger>
								<DropdownMenuContent align="end">
									<DropdownMenuItem onclick|stopPropagation={() => navigateToService(service)}>
										<Globe class="mr-2 size-4" />
										View Details
									</DropdownMenuItem>
									<DropdownMenuSeparator />
									<DropdownMenuItem
										class="text-destructive"
										onclick|stopPropagation={() => {
											deleteTarget = { id: service.id, type: service.type, name: service.name };
											showDeleteDialog = true;
										}}
									>
										<Trash2 class="mr-2 size-4" />
										Delete
									</DropdownMenuItem>
								</DropdownMenuContent>
							</DropdownMenu>
						</div>
					</CardHeader>
					<CardFooter class="flex items-center justify-between text-xs text-muted-foreground pt-2">
						<Badge variant="secondary">
							{service.type}
						</Badge>
						<span>{formatDate(service.created_at)}</span>
					</CardFooter>
				</Card>
			{/each}
		</div>
	{/if}
</div>

<!-- Create Application Dialog -->
<Dialog bind:open={showCreateApp}>
	<DialogContent class="sm:max-w-lg">
		<DialogHeader>
			<DialogTitle>Create Application</DialogTitle>
			<DialogDescription>Add a new application service to this environment.</DialogDescription>
		</DialogHeader>
		<div class="flex flex-col gap-4 py-4">
			<div class="flex flex-col gap-2">
				<Label for="app-name">Name</Label>
				<Input
					id="app-name"
					placeholder="my-application"
					bind:value={newAppName}
				/>
				{#if newAppNameError}
					<p class="text-sm text-destructive">{newAppNameError}</p>
				{/if}
			</div>
			<div class="flex flex-col gap-2">
				<Label for="app-desc">Description</Label>
				<Textarea
					id="app-desc"
					placeholder="Optional description..."
					bind:value={newAppDesc}
					rows="{3}"
				/>
			</div>
		</div>
		<DialogFooter>
			<Button variant="outline" onclick={() => (showCreateApp = false)}>Cancel</Button>
			<Button
				onclick={() => {
					if (!newAppName.trim()) {
						newAppNameError = "Name is required";
						return;
					}
					$createAppMut.mutate();
				}}
				disabled={$createAppMut.isPending}
			>
				{$createAppMut.isPending ? "Creating..." : "Create Application"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<!-- Create Compose Dialog -->
<Dialog bind:open={showCreateCompose}>
	<DialogContent class="sm:max-w-xl">
		<DialogHeader>
			<DialogTitle>Create Compose</DialogTitle>
			<DialogDescription>Add a new Docker Compose service to this environment.</DialogDescription>
		</DialogHeader>
		<div class="flex flex-col gap-4 py-4">
			<div class="flex flex-col gap-2">
				<Label for="compose-name">Name</Label>
				<Input
					id="compose-name"
					placeholder="my-compose"
					bind:value={newComposeName}
				/>
			</div>
			<div class="flex flex-col gap-2">
				<Label for="compose-desc">Description</Label>
				<Textarea
					id="compose-desc"
					placeholder="Optional description..."
					bind:value={newComposeDesc}
					rows="{2}"
				/>
			</div>
			<div class="flex flex-col gap-2">
				<Label for="compose-content">Docker Compose Content</Label>
				<Textarea
					id="compose-content"
					placeholder='version: "3.8"\nservices:\n  web:\n    image: nginx'
					bind:value={newComposeContent}
					rows="{8}"
					class="font-mono text-sm"
				/>
			</div>
		</div>
		<DialogFooter>
			<Button variant="outline" onclick={() => (showCreateCompose = false)}>Cancel</Button>
			<Button
				onclick={() => {
					if (!newComposeName.trim()) return;
					$createComposeMut.mutate();
				}}
				disabled={$createComposeMut.isPending}
			>
				{$createComposeMut.isPending ? "Creating..." : "Create Compose"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<!-- Delete Confirmation Dialog -->
<Dialog bind:open={showDeleteDialog}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Delete Service</DialogTitle>
			<DialogDescription>
				Are you sure you want to delete <strong>{deleteTarget?.name}</strong>?
				This action cannot be undone.
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<Button variant="outline" onclick={() => (showDeleteDialog = false)}>Cancel</Button>
			<Button
				variant="destructive"
				onclick={() => {
					if (deleteTarget) $deleteMut.mutate(deleteTarget);
				}}
				disabled={$deleteMut.isPending}
			>
				{$deleteMut.isPending ? "Deleting..." : "Delete"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
