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
	import { Plus, MoreVertical, Trash2, KeyRound } from "lucide-svelte";
	import { sshKeysApi, type SshKey } from "$lib/api/client";
	import DataTable from "$lib/components/DataTable.svelte";
	import type { ColumnDef } from "@tanstack/svelte-table";
	import { renderSnippet } from "@tanstack/svelte-table";

	let createOpen = $state(false);
	let deleteOpen = $state(false);
	let deletingKey: SshKey | null = $state(null);
	let isCreating = $state(false);
	let isDeleting = $state(false);
	let formName = $state("");
	let formDescription = $state("");
	let formPublicKey = $state("");

	const keys = useQuery(() => sshKeysApi.list());

	function resetCreateForm() {
		formName = "";
		formDescription = "";
		formPublicKey = "";
	}

	async function handleCreate() {
		if (!formName.trim() || !formPublicKey.trim()) return;
		isCreating = true;
		try {
			await sshKeysApi.create({
				name: formName.trim(),
				description: formDescription.trim() || undefined,
				public_key: formPublicKey.trim(),
			});
			createOpen = false;
			resetCreateForm();
			await keys.refetch();
		} catch (e) {
			console.error("Failed to create SSH key:", e);
		} finally {
			isCreating = false;
		}
	}

	async function handleDelete() {
		if (!deletingKey) return;
		isDeleting = true;
		try {
			await sshKeysApi.delete(deletingKey.id);
			deleteOpen = false;
			deletingKey = null;
			await keys.refetch();
		} catch (e) {
			console.error("Failed to delete SSH key:", e);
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

	const columns = $derived<ColumnDef<any, SshKey>[]>([
		{
			accessorKey: "name",
			header: "Name",
		},
		{
			accessorKey: "description",
			header: "Description",
			cell: ({ row }: any) => row.original.description ?? "—",
		},
		{
			accessorKey: "last_used_at",
			header: "Last Used",
			cell: ({ row }: any) => row.original.last_used_at ? formatDate(row.original.last_used_at) : "Never",
		},
		{
			accessorKey: "created_at",
			header: "Created",
			cell: ({ row }: any) => formatDate(row.original.created_at),
		},
		{
			id: "actions",
			header: "Actions",
			cell: ({ row }: any) => renderSnippet(sshKeyActionsSnippet, { key: row.original }),
		},
	]);
</script>

{#snippet sshKeyActionsSnippet({ key }: { key: SshKey })}
	<div class="flex justify-end">
		<DropdownMenu>
			<DropdownMenuTrigger>
				<Button variant="ghost" size="icon" class="size-8">
					<MoreVertical class="size-4" />
				</Button>
			</DropdownMenuTrigger>
			<DropdownMenuContent align="end">
				<DropdownMenuItem class="text-red-600 focus:text-red-600" onclick={() => { deletingKey = key; deleteOpen = true; }}>
					<Trash2 class="size-4 mr-2" />
					Delete
				</DropdownMenuItem>
			</DropdownMenuContent>
		</DropdownMenu>
	</div>
{/snippet}

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex items-center justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">SSH Keys</h1>
				<Dialog open={createOpen} onOpenChange={(v) => createOpen = v}>
					<DialogTrigger>
						<Button>
							<Plus class="size-4" />
							Add Key
						</Button>
					</DialogTrigger>
					<DialogContent>
						<DialogHeader>
							<DialogTitle>Add SSH Key</DialogTitle>
							<DialogDescription>Add an SSH key to connect to remote servers.</DialogDescription>
						</DialogHeader>
						<div class="flex flex-col gap-4 py-4">
							<div class="flex flex-col gap-2">
								<Label for="ssh-name">Name</Label>
								<Input id="ssh-name" placeholder="my-server-key" bind:value={formName} />
							</div>
							<div class="flex flex-col gap-2">
								<Label for="ssh-desc">Description <span class="text-muted-foreground">(optional)</span></Label>
								<Input id="ssh-desc" placeholder="Key for production servers" bind:value={formDescription} />
							</div>
							<div class="flex flex-col gap-2">
								<Label for="ssh-key">Public Key</Label>
								<textarea
									id="ssh-key"
									placeholder="ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI..."
									class="dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 min-h-[120px] rounded-lg border bg-transparent px-2.5 py-1 text-base transition-colors md:text-sm w-full min-w-0 outline-none resize-y font-mono text-xs"
									bind:value={formPublicKey}
								></textarea>
							</div>
						</div>
						<DialogFooter>
							<DialogClose>
								<Button variant="outline">Cancel</Button>
							</DialogClose>
							<Button onclick={handleCreate} disabled={!formName.trim() || !formPublicKey.trim() || isCreating}>
								{isCreating ? "Adding..." : "Add Key"}
							</Button>
						</DialogFooter>
					</DialogContent>
				</Dialog>
			</div>

			{#if keys.isLoading}
				<div class="animate-pulse flex flex-col gap-3">
					{#each Array(3) as _}
						<div class="h-14 bg-muted rounded-lg"></div>
					{/each}
				</div>
			{:else}
				<DataTable
					{columns}
					data={keys.data ?? []}
					searchKeys={["name", "description"]}
					pageSize={10}
					searchable
					searchPlaceholder="Search SSH keys..."
					emptyMessage="No SSH keys found"
				/>
			{/if}
		</div>
	</Card>
</div>

<Dialog open={deleteOpen} onOpenChange={(v) => deleteOpen = v}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Delete SSH Key</DialogTitle>
			<DialogDescription>
				Are you sure you want to remove "{deletingKey?.name}"? Servers using this key will lose access.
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
