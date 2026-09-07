<script lang="ts">
	import { push } from "svelte-spa-router";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Plus, Search, MoreVertical, Pencil, Trash2, BookOpen, Copy } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import {
		Dialog,
		DialogClose,
		DialogContent,
		DialogDescription,
		DialogFooter,
		DialogHeader,
		DialogTitle,
		DialogTrigger,
	} from "$lib/components/ui/dialog";
	import {
		DropdownMenu,
		DropdownMenuContent,
		DropdownMenuItem,
		DropdownMenuTrigger,
	} from "$lib/components/ui/dropdown-menu";
	import { projectsApi, environmentsApi, type Project } from "$lib/api/client";

	let search = $state("");
	let createOpen = $state(false);
	let editOpen = $state(false);
	let deleteOpen = $state(false);
	let newName = $state("");
	let newDescription = $state("");
	let editingProject: Project | null = $state(null);
	let deletingProject: Project | null = $state(null);
	// plan task 10 — duplicate project (POST /projects/{id}/duplicate)
	const duplicateMut = useMutation(
		({ id, name }: { id: string; name: string }) => projectsApi.duplicate(id, name),
		{ onSuccess: () => projects.refetch() },
	);

	const projects = useQuery(() => projectsApi.list());

	const createMut = useMutation(
		(body: { name: string; description?: string }) => projectsApi.create(body),
		{
			onSuccess: () => {
				projects.refetch();
				createOpen = false;
				newName = "";
				newDescription = "";
			},
		},
	);

	const updateMut = useMutation(
		({ id, body }: { id: string; body: { name?: string; description?: string } }) =>
			projectsApi.update(id, body),
		{
			onSuccess: () => {
				projects.refetch();
				editOpen = false;
				editingProject = null;
			},
		},
	);

	const deleteMut = useMutation(
		(id: string) => projectsApi.delete(id),
		{
			onSuccess: () => {
				projects.refetch();
				deleteOpen = false;
				deletingProject = null;
			},
		},
	);

	let filtered = $derived(
		(projects.data ?? []).filter((p: Project) =>
			p.name.toLowerCase().includes(search.toLowerCase()) ||
			(p.description ?? "").toLowerCase().includes(search.toLowerCase()),
		),
	);

	function formatDate(iso: string): string {
		try {
			return new Date(iso).toLocaleDateString("en-US", {
				month: "short",
				day: "numeric",
				year: "numeric",
			});
		} catch {
			return iso;
		}
	}

	function handleCreate() {
		if (!newName.trim()) return;
		createMut.mutate({
			name: newName.trim(),
			description: newDescription.trim() || undefined,
		});
	}

	function handleEdit() {
		if (!editingProject || !newName.trim()) return;
		updateMut.mutate({
			id: editingProject.id,
			body: {
				name: newName.trim(),
				description: newDescription.trim(),
			},
		});
	}

	function handleDelete() {
		if (!deletingProject) return;
		deleteMut.mutate(deletingProject.id);
	}

	function openEdit(project: Project) {
		editingProject = project;
		newName = project.name;
		newDescription = project.description ?? "";
		editOpen = true;
	}

	function openDelete(project: Project) {
		deletingProject = project;
		deleteOpen = true;
	}

	async function navigateToProject(project: Project) {
		try {
			const envs = await environmentsApi.list(project.id);
			const env = envs.find((e) => e.name === "production" || e.name === "Production") || envs[0];
			if (env) {
				push(`/dashboard/project/${project.id}/environment/${env.id}`);
			} else {
				push(`/dashboard/project/${project.id}/environment/none`);
			}
		} catch {
			push(`/dashboard/project/${project.id}/environment/none`);
		}
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<!-- Header -->
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">Projects</h1>
				<div class="flex items-center gap-3">
					<div class="relative">
						<Search class="absolute left-3 top-1/2 -translate-y-1/2 size-4 text-muted-foreground" />
						<Input
							class="pl-9 w-56"
							placeholder="Search projects..."
							bind:value={search}
						/>
					</div>
					<Dialog open={createOpen} onOpenChange={(v) => createOpen = v}>
						<DialogTrigger>
							<Button>
								<Plus class="size-4" />
								New Project
							</Button>
						</DialogTrigger>
						<DialogContent>
							<DialogHeader>
								<DialogTitle>Create Project</DialogTitle>
								<DialogDescription>
									Add a new project to organize your services and environments.
								</DialogDescription>
							</DialogHeader>
							<div class="flex flex-col gap-4 py-4">
								<div class="flex flex-col gap-2">
									<label for="create-name" class="text-sm font-medium">Name</label>
									<Input
										id="create-name"
										placeholder="my-project"
										bind:value={newName}
									/>
								</div>
								<div class="flex flex-col gap-2">
									<label for="create-desc" class="text-sm font-medium">Description</label>
									<Input
										id="create-desc"
										placeholder="Optional description"
										bind:value={newDescription}
									/>
								</div>
							</div>
							<DialogFooter>
								<DialogClose>
									<Button variant="outline">Cancel</Button>
								</DialogClose>
								<Button
									onclick={handleCreate}
									disabled={!newName.trim() || createMut.isPending}
								>
									{createMut.isPending ? "Creating..." : "Create"}
								</Button>
							</DialogFooter>
						</DialogContent>
					</Dialog>
				</div>
			</div>

			<!-- Loading -->
			{#if projects.isLoading}
				<div class="grid grid-cols-1 lg:grid-cols-2 xl:grid-cols-3 2xl:grid-cols-4 gap-5">
					{#each Array(4) as _}
						<div class="rounded-xl border bg-background p-5 min-h-[160px] animate-pulse"></div>
					{/each}
				</div>
			{:else if filtered.length === 0}
				<!-- Empty state -->
				<div class="flex flex-col items-center justify-center gap-4 text-center py-20">
					<BookOpen class="size-10 text-muted-foreground/40" />
					<div>
						<p class="text-sm font-medium">
							{search ? "No projects match your search" : "No projects yet"}
						</p>
						<p class="text-xs text-muted-foreground mt-1">
							{search ? "Try a different search term" : "Create your first project to get started"}
						</p>
					</div>
					{#if !search}
						<Button onclick={() => (createOpen = true)}>
							<Plus class="size-4" />
							New Project
						</Button>
					{/if}
				</div>
			{:else}
				<!-- Project cards -->
				<div class="grid grid-cols-1 lg:grid-cols-2 xl:grid-cols-3 2xl:grid-cols-4 gap-5">
					{#each filtered as project (project.id)}
						<div
							class="rounded-xl border bg-transparent hover:bg-border/50 transition-colors p-5 flex flex-col gap-4 cursor-pointer min-h-[160px]"
							role="button"
							tabindex="0"
							onclick={() => navigateToProject(project)}
							onkeydown={(e) => e.key === "Enter" && navigateToProject(project)}
						>
							<div class="flex items-start justify-between">
								<div class="flex items-center gap-3">
									<div class="size-9 rounded-lg bg-muted flex items-center justify-center">
										<BookOpen class="size-4 text-muted-foreground" />
									</div>
									<div>
										<h3 class="text-sm font-semibold">{project.name}</h3>
										{#if project.description}
											<p class="text-xs text-muted-foreground line-clamp-1">{project.description}</p>
										{/if}
									</div>
								</div>
								<DropdownMenu>
									<DropdownMenuTrigger>
										<Button
											variant="ghost"
											size="icon"
											class="size-8 -mt-1 -mr-2"
											onclick={(e) => e.stopPropagation()}
										>
											<MoreVertical class="size-4" />
										</Button>
									</DropdownMenuTrigger>
									<DropdownMenuContent align="end">
										<DropdownMenuItem
											onclick={(e) => { e.stopPropagation(); duplicateMut.mutate({ id: project.id, name: `${project.name}-copy` }); }}
										>
											<Copy class="size-4 mr-2" />
											Duplicate
										</DropdownMenuItem>
										<DropdownMenuItem
											onclick={(e) => { e.stopPropagation(); openEdit(project); }}
										>
											<Pencil class="size-4 mr-2" />
											Update
										</DropdownMenuItem>
										<DropdownMenuItem
											class="text-red-600 focus:text-red-600"
											onclick={(e) => { e.stopPropagation(); openDelete(project); }}
										>
											<Trash2 class="size-4 mr-2" />
											Delete
										</DropdownMenuItem>
									</DropdownMenuContent>
								</DropdownMenu>
							</div>

							<div class="mt-auto flex items-center justify-between text-xs text-muted-foreground">
								<span>{formatDate(project.created_at)}</span>
							</div>
						</div>
					{/each}
				</div>
			{/if}
		</div>
	</Card>
</div>

<!-- Edit Dialog -->
<Dialog open={editOpen} onOpenChange={(v) => editOpen = v}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Update Project</DialogTitle>
			<DialogDescription>
				Change the project name or description.
			</DialogDescription>
		</DialogHeader>
		<div class="flex flex-col gap-4 py-4">
			<div class="flex flex-col gap-2">
				<label for="edit-name" class="text-sm font-medium">Name</label>
				<Input id="edit-name" bind:value={newName} />
			</div>
			<div class="flex flex-col gap-2">
				<label for="edit-desc" class="text-sm font-medium">Description</label>
				<Input id="edit-desc" bind:value={newDescription} />
			</div>
		</div>
		<DialogFooter>
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button
				onclick={handleEdit}
				disabled={!newName.trim() || updateMut.isPending}
			>
				{updateMut.isPending ? "Saving..." : "Save"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<!-- Delete Confirmation Dialog -->
<Dialog open={deleteOpen} onOpenChange={(v) => deleteOpen = v}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Delete Project</DialogTitle>
			<DialogDescription>
				Are you sure you want to delete "{deletingProject?.name}"? This action cannot be undone.
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button
				variant="destructive"
				onclick={handleDelete}
				disabled={deleteMut.isPending}
			>
				{deleteMut.isPending ? "Deleting..." : "Delete"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
