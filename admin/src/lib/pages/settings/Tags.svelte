<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Tag, Plus, Search, Trash2, Layers } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import {
		Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogClose,
	} from "$lib/components/ui/dialog";
	import { Input } from "$lib/components/ui/input";
	import { tagsApi, projectsApi, type Tag as TagEntity } from "$lib/api/client";

	let search = $state("");
	let showCreate = $state(false);
	let newName = $state("");
	const tags = useQuery(() => tagsApi.list());

	const createMut = useMutation(
		// J-5: BE CreateTagRequest requires organization_id.
		() => tagsApi.create({ name: newName, organization_id: "default" }),
		{
			onSuccess: () => {
				tags.refetch();
				newName = "";
				showCreate = false;
			},
		},
	);

	const deleteMut = useMutation(
		(id: string) => tagsApi.delete(id),
		{ onSuccess: () => tags.refetch() },
	);

	// plan task 19 — bulk assignment to projects (proxy-domains task 10)
	const projects = useQuery(() => projectsApi.list());
	let assigning: TagEntity | null = $state(null);
	let selectedProjects = $state<Record<string, boolean>>({});
	const assignMut = useMutation(
		({ id, ids }: { id: string; ids: string[] }) => tagsApi.bulkAssign(id, ids),
		{
			onSuccess: () => {
				assigning = null;
				selectedProjects = {};
			},
		},
	);
	function openAssign(tag: TagEntity) {
		assigning = tag;
		selectedProjects = {};
	}

	let filtered = $derived(
		(tags.data ?? []).filter((t: { name: string }) =>
			t.name.toLowerCase().includes(search.toLowerCase()),
		),
	);
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">Tags</h1>
				<div class="flex items-center gap-3">
					<Input class="w-56" placeholder="Search tags..." bind:value={search} />
					<Button onclick={() => (showCreate = !showCreate)}>
						<Plus class="size-4" />
						Create Tag
					</Button>
				</div>
			</div>

			{#if showCreate}
				<div class="flex items-center gap-3 max-w-md">
					<Input placeholder="Tag name" bind:value={newName} />
					<Button onclick={() => createMut.mutate()} disabled={!newName}>
						Create
					</Button>
				</div>
			{/if}

			{#if tags.isLoading}
				<div class="animate-pulse flex flex-col gap-3">
					{#each Array(4) as _}
						<div class="h-14 bg-muted rounded-lg"></div>
					{/each}
				</div>
			{:else if filtered.length === 0}
				<div class="flex flex-col items-center justify-center gap-4 py-20 text-center">
					<Tag class="size-10 text-muted-foreground/40" />
					<p class="text-sm text-muted-foreground">
						{search ? "No tags match your search" : "No tags found"}
					</p>
				</div>
			{:else}
				<div class="flex flex-wrap gap-3">
					{#each filtered as tag (tag.id)}
						<span class="inline-flex items-center gap-2 px-3 py-1.5 rounded-full border text-sm">
							{tag.name}
							<Button variant="ghost" size="icon-xs" onclick={() => openAssign(tag)} class="text-muted-foreground hover:text-foreground" aria-label="Assign {tag.name} to projects" title="Assign to projects">
								<Layers class="size-3" />
							</Button>
							<Button variant="ghost" size="icon-xs" onclick={() => deleteMut.mutate(tag.id)} class="text-muted-foreground hover:text-destructive" aria-label="Delete {tag.name}" title="Delete">
								<Trash2 class="size-3" />
							</Button>
						</span>
					{/each}
				</div>
			{/if}
		</div>
	</Card>
</div>

<Dialog open={assigning !== null} onOpenChange={(v) => { if (!v) assigning = null; }}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Assign "{assigning?.name}" to projects</DialogTitle>
			<DialogDescription>The tag is applied to every selected project.</DialogDescription>
		</DialogHeader>
		<div class="flex flex-col gap-2 py-2 max-h-[50vh] overflow-y-auto">
			{#if projects.isLoading}
				<p class="text-sm text-muted-foreground text-center py-4">Loading projects...</p>
			{:else if !projects.data?.length}
				<p class="text-sm text-muted-foreground text-center py-4">No projects found.</p>
			{:else}
				{#each projects.data as project (project.id)}
					<label class="flex items-center gap-2 rounded-lg border px-4 py-2.5 text-sm cursor-pointer hover:bg-muted/40">
						<input type="checkbox" class="accent-primary" bind:checked={selectedProjects[project.id]} />
						{project.name}
					</label>
				{/each}
			{/if}
		</div>
		<DialogFooter>
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button
				onclick={() => assigning && assignMut.mutate({
					id: assigning.id,
					ids: Object.entries(selectedProjects).filter(([, v]) => v).map(([k]) => k),
				})}
				disabled={assignMut.isPending || !Object.values(selectedProjects).some(Boolean)}
			>
				{assignMut.isPending ? "Assigning..." : "Assign"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>