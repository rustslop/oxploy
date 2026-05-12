<script lang="ts">
	import { createMutation, useQueryClient } from "@tanstack/svelte-query";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Plus, Search, Shield, ShieldCheck, Trash2, X } from "lucide-svelte";
	import { usersApi, type User } from "$lib/api/client";

	const queryClient = useQueryClient();
	let search = $state("");
	let showInvite = $state(false);
	let inviteEmail = $state("");
	let invitePassword = $state("");
	let inviteFirstName = $state("");
	let inviteLastName = $state("");
	let deletingUser = $state<User | null>(null);
	let deleteError = $state("");

	const users = useQuery(() => usersApi.list());

	let filtered = $derived(
		(users.data ?? []).filter((u: User) =>
			u.email.toLowerCase().includes(search.toLowerCase()) ||
			(u.first_name + " " + u.last_name).toLowerCase().includes(search.toLowerCase()),
		),
	);

	const inviteMut = createMutation(() => ({
		mutationFn: (body: { email: string; password: string; first_name?: string; last_name?: string }) =>
			usersApi.create(body),
		onSuccess: () => {
			queryClient.invalidateQueries({ queryKey: ["users"] });
			resetInvite();
		},
	}));

	const deleteMut = createMutation(() => ({
		mutationFn: (id: string) => usersApi.delete(id),
		onSuccess: () => {
			queryClient.invalidateQueries({ queryKey: ["users"] });
			deletingUser = null;
			deleteError = "";
		},
		onError: (err: Error) => {
			deleteError = err.message;
		},
	}));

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
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">Users</h1>
				<div class="flex items-center gap-3">
					<Input class="w-56" placeholder="Search users..." bind:value={search} />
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
						<p class="text-xs text-red-500">{inviteMut.error?.message ?? "Failed to create user"}</p>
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
			{:else if filtered.length === 0}
				<div class="flex flex-col items-center justify-center gap-4 py-20 text-center">
					<Shield class="size-10 text-muted-foreground/40" />
					<p class="text-sm text-muted-foreground">
						{search ? "No users match your search" : "No users found"}
					</p>
				</div>
			{:else}
				<div class="rounded-xl border">
					<table class="w-full text-sm">
						<thead>
							<tr class="border-b bg-muted/50">
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">User</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Role</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">2FA</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Joined</th>
								<th class="text-right px-5 py-3 font-medium text-muted-foreground">Actions</th>
							</tr>
						</thead>
						<tbody class="divide-y">
							{#each filtered as user (user.id)}
								<tr class="hover:bg-muted/40 transition-colors">
									<td class="px-5 py-3">
										<div class="flex items-center gap-3">
											<div class="size-8 rounded-full bg-muted flex items-center justify-center text-xs font-medium">
												{(user.first_name?.[0] ?? "").toUpperCase()}{(user.last_name?.[0] ?? "").toUpperCase()}
											</div>
											<div class="flex flex-col min-w-0">
												<span class="font-medium truncate">{user.first_name} {user.last_name}</span>
												<span class="text-xs text-muted-foreground">{user.email}</span>
											</div>
										</div>
									</td>
									<td class="px-5 py-3">
										<span class="inline-flex items-center gap-1.5 text-xs px-2 py-0.5 rounded-full {user.is_admin ? 'bg-primary/10 text-primary' : 'bg-muted text-muted-foreground'}">
											{#if user.is_admin}
												<ShieldCheck class="size-3" />
											{:else}
												<Shield class="size-3" />
											{/if}
											{user.is_admin ? 'Admin' : 'Member'}
										</span>
									</td>
									<td class="px-5 py-3">
										{#if user.two_factor_enabled}
											<span class="text-xs text-emerald-600">Enabled</span>
										{:else}
											<span class="text-xs text-muted-foreground">Disabled</span>
										{/if}
									</td>
									<td class="px-5 py-3 text-muted-foreground">{formatDate(user.created_at)}</td>
									<td class="px-5 py-3 text-right">
										<Button variant="ghost" size="sm" class="text-red-500 hover:text-red-600" onclick={() => { deletingUser = user; deleteError = ""; }}>
											<Trash2 class="size-4" />
										</Button>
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
