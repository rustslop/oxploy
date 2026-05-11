<script lang="ts">
	import { createQuery } from "@tanstack/svelte-query";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Plus, Search, Shield, ShieldCheck } from "lucide-svelte";
	import { usersApi, type User } from "$lib/api/client";

	let search = $state("");

	const users = createQuery(() => ({
		queryKey: ["users"],
		queryFn: () => usersApi.list(),
	}));

	let filtered = $derived(
		(users.data ?? []).filter((u: User) =>
			u.email.toLowerCase().includes(search.toLowerCase()) ||
			(u.firstName + " " + u.lastName).toLowerCase().includes(search.toLowerCase()),
		),
	);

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
					<Button>
						<Plus class="size-4" />
						Invite User
					</Button>
				</div>
			</div>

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
							</tr>
						</thead>
						<tbody class="divide-y">
							{#each filtered as user (user.id)}
								<tr class="hover:bg-muted/40 transition-colors">
									<td class="px-5 py-3">
										<div class="flex items-center gap-3">
											<div class="size-8 rounded-full bg-muted flex items-center justify-center text-xs font-medium">
												{(user.firstName?.[0] ?? "").toUpperCase()}{(user.lastName?.[0] ?? "").toUpperCase()}
											</div>
											<div class="flex flex-col min-w-0">
												<span class="font-medium truncate">{user.firstName} {user.lastName}</span>
												<span class="text-xs text-muted-foreground">{user.email}</span>
											</div>
										</div>
									</td>
									<td class="px-5 py-3">
										<span class="inline-flex items-center gap-1.5 text-xs px-2 py-0.5 rounded-full {user.role === 'admin' ? 'bg-primary/10 text-primary' : 'bg-muted text-muted-foreground'}">
											{#if user.role === 'admin'}
												<ShieldCheck class="size-3" />
											{:else}
												<Shield class="size-3" />
											{/if}
											{user.role}
										</span>
									</td>
									<td class="px-5 py-3">
										{#if user.twoFactorEnabled}
											<span class="text-xs text-emerald-600">Enabled</span>
										{:else}
											<span class="text-xs text-muted-foreground">Disabled</span>
										{/if}
									</td>
									<td class="px-5 py-3 text-muted-foreground">{formatDate(user.createdAt)}</td>
								</tr>
							{/each}
						</tbody>
					</table>
				</div>
			{/if}
		</div>
	</Card>
</div>
