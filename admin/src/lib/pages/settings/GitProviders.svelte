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
	import { Plus, MoreVertical, Trash2, Pencil, GitBranch } from "lucide-svelte";
	import { gitProvidersApi, usersApi, type GitProvider } from "$lib/api/client";

	let createOpen = $state(false);
	let deleteOpen = $state(false);
	let deletingProvider: GitProvider | null = $state(null);
	let isCreating = $state(false);
	let isDeleting = $state(false);
	let editOpen = $state(false);
	let editingProvider: GitProvider | null = $state(null);
	let isEditing = $state(false);
	let editName = $state("");
	let editType = $state("github");
	let formName = $state("");
	let formType = $state("github");
	let createError = $state<string | null>(null);

	const providers = useQuery(() => gitProvidersApi.list());

	function resetCreateForm() {
		formName = "";
		formType = "github";
		createError = null;
	}

	async function handleCreate() {
		if (!formName.trim()) return;
		isCreating = true;
		createError = null;
		try {
			// J-6: BE CreateGitProviderRequest requires provider_type + user_id
			// (the old `type`/`url` fields silently never persisted, so a failed
			// create left the dialog open with no feedback).
			const me = await usersApi.me();
			await gitProvidersApi.create({
				name: formName.trim(),
				provider_type: formType,
				organization_id: "default",
				user_id: me.id,
			});
			createOpen = false;
			resetCreateForm();
			await providers.refetch();
		} catch (e) {
			createError = e instanceof Error ? e.message : "Failed to create git provider";
		} finally {
			isCreating = false;
		}
	}

	function openEdit(provider: GitProvider) {
		editingProvider = provider;
		editName = provider.name;
		editType = provider.provider_type;
		editOpen = true;
	}

	async function handleEdit() {
		if (!editingProvider || !editName.trim()) return;
		isEditing = true;
		try {
			await gitProvidersApi.update(editingProvider.id, {
				name: editName.trim(),
				provider_type: editType,
			});
			editOpen = false;
			editingProvider = null;
			await providers.refetch();
		} catch (e) {
			console.error("Failed to update git provider:", e);
		} finally {
			isEditing = false;
		}
	}

	async function handleDelete() {
		if (!deletingProvider) return;
		isDeleting = true;
		try {
			await gitProvidersApi.delete(deletingProvider.id);
			deleteOpen = false;
			deletingProvider = null;
			await providers.refetch();
		} catch (e) {
			console.error("Failed to delete git provider:", e);
		} finally {
			isDeleting = false;
		}
	}

	function formatDate(iso: string): string {
		try {
			return new Date(iso).toLocaleDateString("en-US", { month: "short", day: "numeric", year: "numeric" });
		} catch {
			return iso;
		}
	}

	const typeBadge: Record<string, string> = {
		github: "bg-gray-100 text-gray-700",
		gitlab: "bg-orange-100 text-orange-700",
		bitbucket: "bg-blue-100 text-blue-700",
		gitea: "bg-teal-100 text-teal-700",
	};
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex items-center justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">Git Providers</h1>
				<Dialog open={createOpen} onOpenChange={(v) => createOpen = v}>
					<DialogTrigger>
						<Button>
							<Plus class="size-4" />
							Add Provider
						</Button>
					</DialogTrigger>
					<DialogContent>
						<DialogHeader>
							<DialogTitle>Add Git Provider</DialogTitle>
							<DialogDescription>Connect a Git hosting provider for deployments.</DialogDescription>
						</DialogHeader>
							<div class="flex flex-col gap-4 py-4">
								<div class="flex flex-col gap-2">
									<Label for="gp-name">Name</Label>
									<Input id="gp-name" placeholder="my-github" bind:value={formName} />
								</div>
								<div class="flex flex-col gap-2">
									<Label for="gp-type">Type</Label>
									<select
										id="gp-type"
										class="dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 h-8 rounded-lg border bg-transparent px-2.5 py-1 text-base transition-colors md:text-sm w-full min-w-0 outline-none"
										bind:value={formType}
									>
										<option value="github">GitHub</option>
										<option value="gitlab">GitLab</option>
										<option value="bitbucket">Bitbucket</option>
										<option value="gitea">Gitea</option>
									</select>
								</div>
								{#if createError}
									<p class="text-sm text-red-600" role="alert">{createError}</p>
								{/if}
							</div>
						<DialogFooter>
							<DialogClose>
								<Button variant="outline">Cancel</Button>
							</DialogClose>
							<Button onclick={handleCreate} disabled={!formName.trim() || isCreating}>
								{isCreating ? "Adding..." : "Add Provider"}
							</Button>
						</DialogFooter>
					</DialogContent>
				</Dialog>
			</div>

			{#if providers.isLoading}
				<div class="animate-pulse flex flex-col gap-3">
					{#each Array(3) as _}
						<div class="h-14 bg-muted rounded-lg"></div>
					{/each}
				</div>
			{:else if !providers.data?.length}
				<div class="flex flex-col items-center justify-center gap-4 py-20 text-center">
					<GitBranch class="size-10 text-muted-foreground/40" />
					<div>
						<p class="text-sm font-medium">No git providers</p>
						<p class="text-xs text-muted-foreground mt-1">Add a Git provider to connect your repositories.</p>
					</div>
				</div>
			{:else}
				<div class="rounded-xl border">
					<table class="w-full text-sm">
						<thead>
							<tr class="border-b bg-muted/50">
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Name</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Type</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Created</th>
								<th class="text-right px-5 py-3 font-medium text-muted-foreground"></th>
							</tr>
						</thead>
						<tbody class="divide-y">
							{#each providers.data as provider (provider.id)}
								<tr class="hover:bg-muted/40 transition-colors">
									<td class="px-5 py-3">
										<div class="flex items-center gap-3">
											<GitBranch class="size-4 text-muted-foreground" />
											<span class="font-medium">{provider.name}</span>
										</div>
									</td>
									<td class="px-5 py-3">
										<span class="text-xs px-2 py-0.5 rounded-full {typeBadge[provider.provider_type] ?? 'bg-muted text-muted-foreground'}">
											{provider.provider_type}
										</span>
									</td>
									<td class="px-5 py-3 text-muted-foreground">{formatDate(provider.created_at)}</td>
									<td class="px-5 py-3 text-right">
										<DropdownMenu>
											<DropdownMenuTrigger>
												<Button variant="ghost" size="icon" class="size-8">
													<MoreVertical class="size-4" />
												</Button>
											</DropdownMenuTrigger>
											<DropdownMenuContent align="end">
												<DropdownMenuItem onclick={() => openEdit(provider)}>
													<Pencil class="size-4 mr-2" />
													Edit
												</DropdownMenuItem>
												<DropdownMenuItem class="text-red-600 focus:text-red-600" onclick={() => { deletingProvider = provider; deleteOpen = true; }}>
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

<Dialog open={editOpen} onOpenChange={(v) => editOpen = v}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Edit Git Provider</DialogTitle>
			<DialogDescription>Update the provider name or type.</DialogDescription>
		</DialogHeader>
		<div class="flex flex-col gap-4 py-2">
			<div class="flex flex-col gap-2">
				<Label for="edit-provider-name">Name</Label>
				<Input id="edit-provider-name" bind:value={editName} />
			</div>
			<div class="flex flex-col gap-2">
				<Label for="edit-provider-type">Type</Label>
				<select
					id="edit-provider-type"
					class="h-9 w-full rounded-md border border-input bg-background px-3 text-sm"
					bind:value={editType}
				>
					<option value="github">GitHub</option>
					<option value="gitlab">GitLab</option>
					<option value="bitbucket">Bitbucket</option>
					<option value="gitea">Gitea</option>
				</select>
			</div>
		</div>
		<DialogFooter>
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button onclick={handleEdit} disabled={isEditing || !editName.trim()}>
				{isEditing ? "Saving..." : "Save changes"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<Dialog open={deleteOpen} onOpenChange={(v) => deleteOpen = v}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Delete Git Provider</DialogTitle>
			<DialogDescription>
				Are you sure you want to remove "{deletingProvider?.name}"? Services using this provider will be affected.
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
