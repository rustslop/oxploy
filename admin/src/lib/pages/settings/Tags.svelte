<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Tag, Plus, Trash2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { tagsApi } from "$lib/api/client";
	import DataTable from "$lib/components/DataTable.svelte";
	import type { ColumnDef } from "@tanstack/svelte-table";
	import { renderSnippet } from "@tanstack/svelte-table";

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

	const columns = $derived<ColumnDef<any, any>[]>([
		{
			accessorKey: "name",
			header: "Name",
		},
		{
			id: "actions",
			header: "Actions",
			cell: ({ row }: any) => renderSnippet(tagActionsSnippet, { tag: row.original }),
		},
	]);
</script>

{#snippet tagActionsSnippet({ tag }: { tag: any })}
	<div class="flex justify-end">
		<Button variant="ghost" size="sm" class="text-red-500 hover:text-destructive" onclick={() => deleteMut.mutate(tag.id)}>
			<Trash2 class="size-4" />
		</Button>
	</div>
{/snippet}

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">Tags</h1>
				<div class="flex items-center gap-3">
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
			{:else}
				<DataTable
					{columns}
					data={tags.data ?? []}
					searchKeys={["name"]}
					pageSize={10}
					searchable
					searchPlaceholder="Search tags..."
					emptyMessage="No tags found"
				/>
			{/if}
		</div>
	</Card>
</div>
