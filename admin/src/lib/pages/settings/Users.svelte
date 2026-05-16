<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Plus, Shield, ShieldCheck, Trash2, X } from "lucide-svelte";
	import { usersApi, type User } from "$lib/api/client";
	import DataTable from "$lib/components/DataTable.svelte";
	import type { ColumnDef } from "@tanstack/svelte-table";
	import { renderSnippet } from "@tanstack/svelte-table";

	let showInvite = $state(false);
	let inviteEmail = $state("");
	let invitePassword = $state("");
	let inviteFirstName = $state("");
	let inviteLastName = $state("");
	let deletingUser = $state<User | null>(null);
	let deleteError = $state("");

	const users = useQuery(() => usersApi.list());

	const inviteMut = useMutation(
		(body: { email: string; password: string; first_name?: string; last_name?: string }) =>
			usersApi.create(body),
		{
			onSuccess: () => {
				users.refetch();
				resetInvite();
			},
		},
	);

	const deleteMut = useMutation(
		(id: string) => usersApi.delete(id),
		{
			onSuccess: () => {
				users.refetch();
				deletingUser = null;
				deleteError = "";
			},
			onError: (err: string) => {
				deleteError = err;
			},
		},
	);

	function resetInvite() {
		showInvite = false;
		inviteEmail = "";
		invitePassword = "";
		inviteFirstName = "";
		inviteLastName = "";
	}

	function handleInvite() {
		if (!inviteEmail.trim() || !invitePassword.trim()) return;
		inviteMut.mutate({
			email: inviteEmail.trim(),
			password: invitePassword,
			first_name: inviteFirstName.trim() || undefined,
			last_name: inviteLastName.trim() || undefined,
		});
	}

	function formatDate(iso: string): string {
		try {
			return new Date(iso).toLocaleDateString("en-US", { month: "short", day: "numeric", year: "numeric" });
		} catch {
			return iso;
		}
	}

	const columns = $derived<ColumnDef<any, User>[]>([
		{
			accessorKey: "first_name",
			header: "User",
			cell: ({ row }: any) => `${row.original.first_name} ${row.original.last_name} <${row.original.email}>`,
		},
		{
			accessorKey: "is_admin",
			header: "Role",
			cell: ({ row }: any) => row.original.is_admin ? "Admin" : "Member",
		},
		{
			accessorKey: "two_factor_enabled",
			header: "2FA",
			cell: ({ row }: any) => row.original.two_factor_enabled ? "Enabled" : "Disabled",
		},
		{
			accessorKey: "created_at",
			header: "Joined",
			cell: ({ row }: any) => formatDate(row.original.created_at),
		},
		{
			id: "actions",
			header: "Actions",
			cell: ({ row }: any) => renderSnippet(userActionsSnippet, { user: row.original }),
		},
	]);
</script>

{#snippet userActionsSnippet({ user }: { user: User })}
	<div class="flex justify-end">
		<Button variant="ghost" size="sm" class="text-red-500 hover:text-red-600" onclick={() => { deletingUser = user; deleteError = ""; }}>
			<Trash2 class="size-4" />
		</Button>
	</div>
{/snippet}

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">Users</h1>
				<div class="flex items-center gap-3">
					<Button onclick={() => (showInvite = true)}>
						<Plus class="size-4" />
						Invite User
					</Button>
				</div>
			</div>

			{#if showInvite}
				<div class="rounded-xl border bg-card p-6 flex flex-col gap-4 max-w-lg">
					<div class="flex items-center justify-between">
						<h2 class="text-sm font-semibold">Invite User</h2>
						<Button variant="ghost" size="sm" onclick={resetInvite}>
							<X class="size-4" />
						</Button>
					</div>
					<div class="grid grid-cols-2 gap-3">
						<div class="flex flex-col gap-2">
							<Label for="inv-first">First name</Label>
							<Input id="inv-first" bind:value={inviteFirstName} placeholder="John" />
						</div>
						<div class="flex flex-col gap-2">
							<Label for="inv-last">Last name</Label>
							<Input id="inv-last" bind:value={inviteLastName} placeholder="Doe" />
						</div>
					</div>
					<div class="flex flex-col gap-2">
						<Label for="inv-email">Email</Label>
						<Input id="inv-email" type="email" bind:value={inviteEmail} placeholder="user@example.com" />
					</div>
					<div class="flex flex-col gap-2">
						<Label for="inv-pw">Password</Label>
						<Input id="inv-pw" type="password" bind:value={invitePassword} placeholder="Minimum 8 characters" />
					</div>
					{#if inviteMut.isError}
						<p class="text-xs text-red-500">{inviteMut.error ?? "Failed to create user"}</p>
					{/if}
					<div class="flex items-center gap-2">
						<Button onclick={handleInvite} disabled={!inviteEmail.trim() || !invitePassword.trim() || inviteMut.isPending}>
							{inviteMut.isPending ? "Creating..." : "Create User"}
						</Button>
						<Button variant="outline" onclick={resetInvite}>Cancel</Button>
					</div>
				</div>
			{/if}

			{#if deletingUser}
				<div class="rounded-xl border border-red-200 bg-card p-6 flex flex-col gap-4 max-w-lg">
					<h2 class="text-sm font-semibold text-red-600">Delete User</h2>
					<p class="text-sm text-muted-foreground">
						Are you sure you want to delete <strong>{deletingUser.first_name} {deletingUser.last_name}</strong> ({deletingUser.email})? This action cannot be undone.
					</p>
					{#if deleteError}
						<p class="text-xs text-red-500">{deleteError}</p>
					{/if}
					<div class="flex items-center gap-2">
						<Button variant="destructive" onclick={() => deleteMut.mutate(deletingUser!.id)} disabled={deleteMut.isPending}>
							{deleteMut.isPending ? "Deleting..." : "Delete User"}
						</Button>
						<Button variant="outline" onclick={() => { deletingUser = null; deleteError = ""; }}>Cancel</Button>
					</div>
				</div>
			{/if}

			{#if users.isLoading}
				<div class="animate-pulse flex flex-col gap-3">
					{#each Array(4) as _}
						<div class="h-14 bg-muted rounded-lg"></div>
					{/each}
				</div>
			{:else}
				<DataTable
					{columns}
					data={users.data ?? []}
					searchKeys={["email", "first_name", "last_name"]}
					pageSize={10}
					searchable
					searchPlaceholder="Search users..."
					emptyMessage="No users found"
				/>
			{/if}
		</div>
	</Card>
</div>
