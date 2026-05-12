<script lang="ts">
	import { push } from "svelte-spa-router";
	import { createMutation } from "@tanstack/svelte-query";
	import { useQuery } from "$lib/api/use-query.svelte";
	import {
		ArrowLeft,
		Play,
		Square,
		RotateCcw,
		RefreshCw,
		Trash2,
		Globe,
		GitBranch,
		ExternalLink,
		Save,
		Plus,
		X,
		ChevronRight,
	} from "lucide-svelte";
	import {
		Card,
		CardHeader,
		CardTitle,
		CardDescription,
		CardContent,
	} from "$lib/components/ui/card";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import { Badge } from "$lib/components/ui/badge";
	import { Label } from "$lib/components/ui/label";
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
		applicationsApi,
		deploymentsApi,
		type Application,
		type Deployment,
	} from "$lib/api/client";

	let { params }: { params: { projectId: string; envId: string; serviceId: string } } = $props();
	const projectId = $derived(params.projectId);
	const envId = $derived(params.envId);
	const serviceId = $derived(params.serviceId);

	let activeTab = $state("general");
	let showDelete = $state(false);

	// Env vars editor state
	let envVarKey = $state("");
	let envVarValue = $state("");
	let envVars = $state<Record<string, string>>({});

	const appQuery = useQuery(() => applicationsApi.get(serviceId));
	const deploymentsQuery = useQuery(() => deploymentsApi.listByApp(serviceId));

	const app = $derived(appQuery.data as Application | null);
	const deployments = $derived((deploymentsQuery.data as Deployment[] | null) || []);

	const deployMut = createMutation({
		mutationFn: () => applicationsApi.deploy(serviceId),
		onSuccess: () => {
			appQuery.refetch();
			deploymentsQuery.refetch();
		},
	});

	const stopMut = createMutation({
		mutationFn: () => applicationsApi.stop(serviceId),
		onSuccess: () => {
			appQuery.refetch();
		},
	});

	const startMut = createMutation({
		mutationFn: () => applicationsApi.start(serviceId),
		onSuccess: () => {
			appQuery.refetch();
		},
	});

	const redeployMut = createMutation({
		mutationFn: () => applicationsApi.redeploy(serviceId),
		onSuccess: () => {
			appQuery.refetch();
			deploymentsQuery.refetch();
		},
	});

	const deleteMut = createMutation({
		mutationFn: () => applicationsApi.delete(serviceId),
		onSuccess: () => {
			push(`/dashboard/project/${projectId}/environment/${envId}`);
		},
	});

	const saveEnvMut = createMutation({
		mutationFn: () => applicationsApi.saveEnvironment(serviceId, envVars),
		onSuccess: () => {
			appQuery.refetch();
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

	function deploymentStatusColor(status: string | null): string {
		if (!status) return "bg-gray-400";
		switch (status) {
			case "running":
				return "bg-blue-500";
			case "done":
				return "bg-green-500";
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

	function addEnvVar() {
		if (envVarKey.trim()) {
			envVars = { ...envVars, [envVarKey.trim()]: envVarValue };
			envVarKey = "";
			envVarValue = "";
		}
	}

	function removeEnvVar(key: string) {
		const next = { ...envVars };
		delete next[key];
		envVars = next;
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
				<span class="flex items-center gap-1.5">
					<span class="size-3 rounded-full {statusColor(app?.application_status || '')}"></span>
				</span>
				<div>
					<h1 class="text-2xl font-bold tracking-tight">{app?.name || "Loading..."}</h1>
					{#if app?.description}
						<p class="text-sm text-muted-foreground">{app.description}</p>
					{/if}
				</div>
			</div>
		</div>
		<div class="flex items-center gap-2">
			<Badge variant="outline" class="font-mono text-xs">
				{app?.application_status || "unknown"}
			</Badge>
			<Button
				size="sm"
				variant="outline"
				onclick={() => $deployMut.mutate()}
				disabled="{$deployMut.isPending || app?.application_status === 'running'}"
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
					<DropdownMenuItem onclick={() => $redeployMut.mutate()} disabled="{$redeployMut.isPending}">
						<RotateCcw class="mr-2 size-4" />
						Redeploy
					</DropdownMenuItem>
					<DropdownMenuItem onclick={() => appQuery.refetch()}>
						<RefreshCw class="mr-2 size-4" />
						Refresh
					</DropdownMenuItem>
					<DropdownMenuSeparator />
					<DropdownMenuItem
						class="text-destructive"
						onclick={() => (showDelete = true)}
					>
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
			<TabsPrimitive.Trigger value="environment" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Environment</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="deployments" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Deployments</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="advanced" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Advanced</TabsPrimitive.Trigger>
		</TabsPrimitive.List>

		<!-- General Tab -->
		<TabsPrimitive.Content value="general" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<div class="grid grid-cols-1 md:grid-cols-2 gap-6">
				<Card>
					<CardHeader>
						<CardTitle class="text-base">Service Info</CardTitle>
					</CardHeader>
					<CardContent class="space-y-3">
						<div class="flex justify-between text-sm">
							<span class="text-muted-foreground">App Name</span>
							<span class="font-mono">{app?.app_name || "-"}</span>
						</div>
						<div class="flex justify-between text-sm">
							<span class="text-muted-foreground">Status</span>
							<div class="flex items-center gap-1.5">
								<span class="size-2 rounded-full {statusColor(app?.application_status || '')}"></span>
								<span>{statusLabel(app?.application_status || '')}</span>
							</div>
						</div>
						<div class="flex justify-between text-sm">
							<span class="text-muted-foreground">Build Type</span>
							<Badge variant="secondary">{app?.build_type || "-"}</Badge>
						</div>
						<div class="flex justify-between text-sm">
							<span class="text-muted-foreground">Source Type</span>
							<Badge variant="secondary">{app?.source_type || "-"}</Badge>
						</div>
						<div class="flex justify-between text-sm">
							<span class="text-muted-foreground">Created</span>
							<span>{formatDate(app?.created_at || null)}</span>
						</div>
					</CardContent>
				</Card>

				<Card>
					<CardHeader>
						<CardTitle class="text-base">Source</CardTitle>
					</CardHeader>
					<CardContent class="space-y-3">
						{#if app?.repo_url}
							<div class="flex items-center gap-2 text-sm">
								<GitBranch class="size-4 text-muted-foreground" />
								<a
									href="{app.repo_url}"
									target="_blank"
									rel="noopener"
									class="text-primary hover:underline flex items-center gap-1"
								>
									{app.repo_url}
									<ExternalLink class="size-3" />
								</a>
							</div>
						{:else}
							<p class="text-sm text-muted-foreground">No repository connected.</p>
						{/if}
						{#if app?.branch}
							<div class="flex justify-between text-sm">
								<span class="text-muted-foreground">Branch</span>
								<Badge variant="outline">{app.branch}</Badge>
							</div>
						{/if}
					</CardContent>
				</Card>
			</div>
		</TabsPrimitive.Content>

		<!-- Environment Tab -->
		<TabsPrimitive.Content value="environment" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<Card>
				<CardHeader class="flex flex-row items-center justify-between">
					<CardTitle class="text-base">Environment Variables</CardTitle>
					<Button
						size="sm"
						onclick={() => $saveEnvMut.mutate()}
						disabled="{$saveEnvMut.isPending}"
					>
						<Save class="mr-2 size-4" />
						{$saveEnvMut.isPending ? "Saving..." : "Save"}
					</Button>
				</CardHeader>
				<CardContent>
					<div class="flex flex-col gap-3">
						{#each Object.entries(envVars) as [key, value] (key)}
							<div class="flex items-center gap-2">
								<input value="{key}" class="flex-1 font-mono text-sm h-9 w-full rounded-md border border-input bg-transparent px-3 py-1" disabled />
								<input value="{value}" class="flex-1 font-mono text-sm h-9 w-full rounded-md border border-input bg-transparent px-3 py-1" disabled />
								<Button
									variant="ghost"
									size="icon"
									class="size-8"
									onclick={() => removeEnvVar(key)}
								>
									<X class="size-4" />
								</Button>
							</div>
						{/each}
						<div class="flex items-center gap-2 pt-3 border-t">
							<Input
								placeholder="KEY"
								class="flex-1 font-mono text-sm"
								bind:value="{envVarKey}"
							/>
							<Input
								placeholder="value"
								class="flex-1 font-mono text-sm"
								bind:value="{envVarValue}"
							/>
							<Button
								variant="outline"
								size="icon"
								class="size-8"
								onclick="{addEnvVar}"
								disabled="{!envVarKey.trim()}"
							>
								<Plus class="size-4" />
							</Button>
						</div>
					</div>
					{#if Object.keys(envVars).length === 0}
						<p class="text-sm text-muted-foreground text-center py-8">
							No environment variables configured.
						</p>
					{/if}
				</CardContent>
			</Card>
		</TabsPrimitive.Content>

		<!-- Deployments Tab -->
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
									<div class="flex items-center gap-3">
										<span class="size-2.5 rounded-full {deploymentStatusColor(dep.status)}"></span>
										<div>
											<p class="text-sm font-medium">{dep.title}</p>
											<p class="text-xs text-muted-foreground">
												{formatDate(dep.created_at)}
												{#if dep.finished_at}
													<ChevronRight class="inline size-3 mx-1" />
													{formatDate(dep.finished_at)}
												{/if}
											</p>
										</div>
									</div>
									<div class="flex items-center gap-2">
										<Badge variant="secondary">
											{dep.status || "pending"}
										</Badge>
										{#if dep.error_message}
											<span class="text-xs text-destructive max-w-xs truncate" title="{dep.error_message}">
												{dep.error_message}
											</span>
										{/if}
									</div>
								</div>
							{/each}
						</div>
					{/if}
				</CardContent>
			</Card>
		</TabsPrimitive.Content>

		<!-- Advanced Tab -->
		<TabsPrimitive.Content value="advanced" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<div class="grid grid-cols-1 md:grid-cols-2 gap-6">
				<Card>
					<CardHeader>
						<CardTitle class="text-base">Service Details</CardTitle>
					</CardHeader>
					<CardContent class="space-y-3">
						<div class="flex justify-between text-sm">
							<span class="text-muted-foreground">ID</span>
							<span class="font-mono text-xs">{app?.id}</span>
						</div>
						<div class="flex justify-between text-sm">
							<span class="text-muted-foreground">App Name</span>
							<span class="font-mono">{app?.app_name}</span>
						</div>
						<div class="flex justify-between text-sm">
							<span class="text-muted-foreground">Environment ID</span>
							<span class="font-mono text-xs">{app?.environment_id}</span>
						</div>
						<div class="flex justify-between text-sm">
							<span class="text-muted-foreground">Server ID</span>
							<span class="font-mono text-xs">{app?.server_id || "Local"}</span>
						</div>
					</CardContent>
				</Card>

				<Card>
					<CardHeader>
						<CardTitle class="text-base text-destructive">Danger Zone</CardTitle>
					</CardHeader>
					<CardContent>
						<p class="text-sm text-muted-foreground mb-4">
							Permanently delete this application and all associated resources.
						</p>
						<Button variant="destructive" onclick={() => (showDelete = true)}>
							<Trash2 class="mr-2 size-4" />
							Delete Application
						</Button>
					</CardContent>
				</Card>
			</div>
		</TabsPrimitive.Content>
	</TabsPrimitive.Root>
</div>

<!-- Delete Confirmation -->
<Dialog bind:open="{showDelete}">
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Delete Application</DialogTitle>
			<DialogDescription>
				Are you sure you want to delete <strong>{app?.name}</strong>?
				This will remove all deployments, environment variables, and configurations.
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<Button variant="outline" onclick={() => (showDelete = false)}>Cancel</Button>
			<Button
				variant="destructive"
				onclick={() => $deleteMut.mutate()}
				disabled="{$deleteMut.isPending}"
			>
				{$deleteMut.isPending ? "Deleting..." : "Delete Application"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
