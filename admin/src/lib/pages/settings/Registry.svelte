<script lang="ts" module>
	// J-27: the BE requires a valid `registry_url` (#[garde(url)]) for every
	// registry type, but the create form only collected a URL for "custom".
	// Default it per provider type like upstream Dokploy (dockerhub →
	// https://index.docker.io/v1/); ecr URLs are account-specific
	// (https://<account>.dkr.ecr.<region>.amazonaws.com), so the form collects
	// those explicitly.
	export function defaultRegistryUrl(type: string): string {
		switch (type) {
			case "dockerhub":
				return "https://index.docker.io/v1/";
			case "gcr":
				return "https://gcr.io";
			case "ghcr":
				return "https://ghcr.io";
			default:
				return "";
		}
	}
</script>

<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import {
		Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger, DialogClose,
	} from "$lib/components/ui/dialog";
	import {
		DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger,
	} from "$lib/components/ui/dropdown-menu";
	import { Plus, MoreVertical, Trash2, Container, PlugZap, Pencil, CheckCircle2, XCircle, X } from "lucide-svelte";
	import { registryApi, type Registry } from "$lib/api/client";

	let createOpen = $state(false);
	let deleteOpen = $state(false);
	let deletingRegistry: Registry | null = $state(null);
	let isCreating = $state(false);
	let isDeleting = $state(false);
	let formName = $state("");
	let formUrl = $state("");
	let formType = $state("dockerhub");
	let formUsername = $state("");
	let formPassword = $state("");
	let toast: { ok: boolean; message: string } | null = $state(null);

	const registries = useQuery(() => registryApi.list());

	// plan task 19 — test-connection + edit (proxy-domains task 8)
	let testingId = $state<string | null>(null);
	let testResults = $state<Record<string, { ok: boolean }>>({});
	async function handleTest(reg: Registry) {
		testingId = reg.id;
		try {
			testResults[reg.id] = await registryApi.testConnection(reg.id);
		} catch (e) {
			testResults[reg.id] = { ok: false };
			console.error("Registry test failed", e);
		} finally {
			testingId = null;
		}
	}

	let editOpen = $state(false);
	let editingRegistry: Registry | null = $state(null);
	let editName = $state("");
	let editPrefix = $state("");
	let editUsername = $state("");
	let editPassword = $state("");
	let isSavingEdit = $state(false);
	function openEdit(reg: Registry) {
		editingRegistry = reg;
		editName = reg.registry_name;
		editPrefix = reg.image_prefix ?? "";
		editUsername = reg.username;
		editPassword = "";
		editOpen = true;
	}
	async function handleSaveEdit() {
		if (!editingRegistry) return;
		isSavingEdit = true;
		try {
			await registryApi.update(editingRegistry.id, {
				registry_name: editName.trim(),
				image_prefix: editPrefix.trim(),
				username: editUsername.trim(),
				password: editPassword || undefined,
			});
			editOpen = false;
			editingRegistry = null;
			await registries.refetch();
		} catch (e) {
			toast = { ok: false, message: e instanceof Error ? e.message : "Failed to update registry" };
			console.error("Failed to update registry:", e);
		} finally {
			isSavingEdit = false;
		}
	}

	const typeBadge: Record<string, string> = {
		dockerhub: "bg-blue-100 text-blue-700",
		ecr: "bg-orange-100 text-orange-700",
		gcr: "bg-red-100 text-red-700",
		ghcr: "bg-purple-100 text-purple-700",
		gitlab: "bg-orange-100 text-orange-700",
		custom: "bg-muted text-muted-foreground",
	};

	function resetCreateForm() {
		formName = "";
		formUrl = "";
		formType = "dockerhub";
		formUsername = "";
		formPassword = "";
	}

	async function handleCreate() {
		if (!formName.trim()) return;
		isCreating = true;
		try {
			await registryApi.create({
				registry_name: formName.trim(),
				registry_url: formUrl.trim() || defaultRegistryUrl(formType),
				registry_type: formType,
				username: formUsername.trim(),
				password: formPassword || undefined,
				organization_id: "default",
			});
			createOpen = false;
			resetCreateForm();
			await registries.refetch();
		} catch (e) {
			toast = { ok: false, message: e instanceof Error ? e.message : "Failed to create registry" };
			console.error("Failed to create registry:", e);
		} finally {
			isCreating = false;
		}
	}

	async function handleDelete() {
		if (!deletingRegistry) return;
		isDeleting = true;
		try {
			await registryApi.delete(deletingRegistry.id);
			deleteOpen = false;
			deletingRegistry = null;
			await registries.refetch();
		} catch (e) {
			console.error("Failed to delete registry:", e);
		} finally {
			isDeleting = false;
		}
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex items-center justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">Registry</h1>
				<Dialog open={createOpen} onOpenChange={(v) => createOpen = v}>
					<DialogTrigger>
						<Button>
							<Plus class="size-4" />
							Add Registry
						</Button>
					</DialogTrigger>
					<DialogContent>
						<DialogHeader>
							<DialogTitle>Add Registry</DialogTitle>
							<DialogDescription>Connect a Docker registry to push and pull images.</DialogDescription>
						</DialogHeader>
						<div class="flex flex-col gap-4 py-4">
							<div class="flex flex-col gap-2">
								<Label for="reg-name">Registry Name</Label>
								<Input id="reg-name" placeholder="my-registry" bind:value={formName} />
							</div>
							<div class="flex flex-col gap-2">
								<Label for="reg-type">Type</Label>
								<select
									id="reg-type"
									class="dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 h-8 rounded-lg border bg-transparent px-2.5 py-1 text-base transition-colors md:text-sm w-full min-w-0 outline-none"
									bind:value={formType}
								>
									<option value="dockerhub">Docker Hub</option>
									<option value="ecr">Amazon ECR</option>
									<option value="gcr">Google GCR</option>
									<option value="ghcr">GitHub GHCR</option>
									<option value="custom">Custom</option>
								</select>
							</div>
							{#if formType === "custom" || formType === "ecr"}
								<div class="flex flex-col gap-2">
									<Label for="reg-url">{formType === "ecr" ? "ECR Registry URL" : "Registry URL"}</Label>
									<Input
										id="reg-url"
										placeholder={formType === "ecr"
											? "https://123456789012.dkr.ecr.us-east-1.amazonaws.com"
											: "https://registry.example.com"}
										bind:value={formUrl}
									/>
								</div>
							{/if}
							<div class="grid grid-cols-2 gap-3">
								<div class="flex flex-col gap-2">
									<Label for="reg-user">Username</Label>
									<Input id="reg-user" placeholder="user" bind:value={formUsername} />
								</div>
								<div class="flex flex-col gap-2">
									<Label for="reg-pass">Password</Label>
									<Input id="reg-pass" type="password" placeholder="••••••••" bind:value={formPassword} />
								</div>
							</div>
						</div>
						<DialogFooter>
							<DialogClose>
								<Button variant="outline">Cancel</Button>
							</DialogClose>
							<Button onclick={handleCreate} disabled={!formName.trim() || isCreating}>
								{isCreating ? "Adding..." : "Add Registry"}
							</Button>
						</DialogFooter>
					</DialogContent>
				</Dialog>
			</div>

			{#if registries.isLoading}
				<div class="animate-pulse flex flex-col gap-3">
					{#each Array(2) as _}
						<div class="h-16 bg-muted rounded-lg"></div>
					{/each}
				</div>
			{:else if !registries.data?.length}
				<div class="flex flex-col items-center justify-center gap-4 py-20 text-center">
					<Container class="size-10 text-muted-foreground/40" />
					<div>
						<p class="text-sm font-medium">No registries configured</p>
						<p class="text-xs text-muted-foreground mt-1">Add a Docker registry to push and pull images.</p>
					</div>
				</div>
			{:else}
				<div class="rounded-xl border">
					<table class="w-full text-sm">
						<thead>
							<tr class="border-b bg-muted/50">
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Name</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">URL</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Type</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Image Prefix</th>
								<th class="text-right px-5 py-3 font-medium text-muted-foreground"></th>
							</tr>
						</thead>
						<tbody class="divide-y">
							{#each registries.data as reg (reg.id)}
								<tr class="hover:bg-muted/40 transition-colors">
									<td class="px-5 py-3 font-medium">{reg.registry_name}</td>
									<td class="px-5 py-3 text-muted-foreground font-mono text-xs">{reg.registry_url}</td>
									<td class="px-5 py-3">
										<span class="text-xs px-2 py-0.5 rounded-full {typeBadge[reg.registry_type] ?? typeBadge.custom}">
											{reg.registry_type}
										</span>
									</td>
									<td class="px-5 py-3 text-muted-foreground">{reg.image_prefix ?? "—"}</td>
									<td class="px-5 py-3">
										{#if testResults[reg.id]}
											<span class="text-xs {testResults[reg.id].ok ? 'text-emerald-600' : 'text-red-600'}">
												{testResults[reg.id].ok ? "Connected" : "Failed"}
											</span>
										{/if}
									</td>
									<td class="px-5 py-3 text-right">
										<DropdownMenu>
											<DropdownMenuTrigger>
												<Button variant="ghost" size="icon" class="size-8">
													<MoreVertical class="size-4" />
												</Button>
											</DropdownMenuTrigger>
											<DropdownMenuContent align="end">
										<DropdownMenuItem onclick={() => handleTest(reg)} disabled={testingId === reg.id}>
											<PlugZap class="size-4 mr-2" />
											{testingId === reg.id ? "Testing..." : "Test Connection"}
										</DropdownMenuItem>
										<DropdownMenuItem onclick={() => openEdit(reg)}>
											<Pencil class="size-4 mr-2" />
											Edit
										</DropdownMenuItem>
										<DropdownMenuItem class="text-red-600 focus:text-red-600" onclick={() => { deletingRegistry = reg; deleteOpen = true; }}>
													<Trash2 class="size-4 mr-2" />
													Delete
												</DropdownMenuItem>
											</DropdownMenuContent>
										</DropdownMenu>
									</td>
								</tr>
							{/each}
						</tbody>
					</table>
				</div>
			{/if}
		</div>
	</Card>
</div>

<Dialog open={deleteOpen} onOpenChange={(v) => deleteOpen = v}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Delete Registry</DialogTitle>
			<DialogDescription>
				Are you sure you want to remove "{deletingRegistry?.registry_name}"? Services using this registry will be affected.
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button variant="destructive" onclick={handleDelete} disabled={isDeleting}>
				{isDeleting ? "Deleting..." : "Delete"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<Dialog open={editOpen} onOpenChange={(v) => editOpen = v}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Edit Registry</DialogTitle>
			<DialogDescription>Update credentials for "{editingRegistry?.registry_name}". Leave password empty to keep it.</DialogDescription>
		</DialogHeader>
		<div class="flex flex-col gap-4 py-4">
			<div class="flex flex-col gap-2">
				<Label for="edit-reg-name">Registry Name</Label>
				<Input id="edit-reg-name" bind:value={editName} />
			</div>
			<div class="flex flex-col gap-2">
				<Label for="edit-reg-prefix">Image Prefix</Label>
				<Input id="edit-reg-prefix" placeholder="myorg" bind:value={editPrefix} />
			</div>
			<div class="grid grid-cols-2 gap-3">
				<div class="flex flex-col gap-2">
					<Label for="edit-reg-user">Username</Label>
					<Input id="edit-reg-user" bind:value={editUsername} />
				</div>
				<div class="flex flex-col gap-2">
					<Label for="edit-reg-pass">Password</Label>
					<Input id="edit-reg-pass" type="password" placeholder="unchanged" bind:value={editPassword} />
				</div>
			</div>
		</div>
		<DialogFooter>
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button onclick={handleSaveEdit} disabled={!editName.trim() || isSavingEdit}>
				{isSavingEdit ? "Saving..." : "Save"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

{#if toast}
	<div class="fixed bottom-4 right-4 z-50 flex items-center gap-2 px-4 py-3 rounded-lg shadow-lg border {toast.ok ? 'bg-emerald-50 border-emerald-200 text-emerald-700 dark:bg-emerald-950 dark:border-emerald-800 dark:text-emerald-300' : 'bg-red-50 border-red-200 text-red-700 dark:bg-red-950 dark:border-red-800 dark:text-red-300'}">
		{#if toast.ok}
			<CheckCircle2 class="size-4" />
		{:else}
			<XCircle class="size-4" />
		{/if}
		<span class="text-sm font-medium max-w-[360px] truncate">{toast.message}</span>
		<Button variant="ghost" size="icon" class="size-6 ml-2" onclick={() => toast = null}>
			<X class="size-3" />
		</Button>
	</div>
{/if}
