<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Tag, Plus, Search, Trash2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { tagsApi } from "$lib/api/client";

	let search = $state("");
	let showCreate = $state(false);
	let newName = $state("");
	const tags = useQuery(() => tagsApi.list());

	const createMut = useMutation(
		() => tagsApi.create({ name: newName }),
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
							<button onclick={() => deleteMut.mutate(tag.id)} class="text-muted-foreground hover:text-destructive">
								<Trash2 class="size-3" />
							</button>
						</span>
					{/each}
				</div>
			{/if}
		</div>
	</Card>
</div>
