<script lang="ts">
	import { createQuery } from "@tanstack/svelte-query";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Plus, KeyRound } from "lucide-svelte";
	import { sshKeysApi, type SshKey } from "$lib/api/client";

	const keys = createQuery(() => ({
		queryKey: ["ssh-keys"],
		queryFn: () => sshKeysApi.list(),
	}));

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
			<div class="flex items-center justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">SSH Keys</h1>
				<Button>
					<Plus class="size-4" />
					Add Key
				</Button>
			</div>

			{#if keys.isLoading}
				<div class="animate-pulse flex flex-col gap-3">
					{#each Array(3) as _}
						<div class="h-14 bg-muted rounded-lg"></div>
					{/each}
				</div>
			{:else if !keys.data?.length}
				<div class="flex flex-col items-center justify-center gap-4 py-20 text-center">
					<KeyRound class="size-10 text-muted-foreground/40" />
					<div>
						<p class="text-sm font-medium">No SSH keys</p>
						<p class="text-xs text-muted-foreground mt-1">Add an SSH key to connect to remote servers.</p>
					</div>
				</div>
			{:else}
				<div class="rounded-xl border">
					<table class="w-full text-sm">
						<thead>
							<tr class="border-b bg-muted/50">
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Name</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Description</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Last Used</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Created</th>
							</tr>
						</thead>
						<tbody class="divide-y">
							{#each keys.data as key (key.sshKeyId)}
								<tr class="hover:bg-muted/40 transition-colors">
									<td class="px-5 py-3">
										<div class="flex items-center gap-3">
											<KeyRound class="size-4 text-muted-foreground" />
											<span class="font-medium">{key.name}</span>
										</div>
									</td>
									<td class="px-5 py-3 text-muted-foreground">{key.description ?? "—"}</td>
									<td class="px-5 py-3 text-muted-foreground">{key.lastUsedAt ? formatDate(key.lastUsedAt) : "Never"}</td>
									<td class="px-5 py-3 text-muted-foreground">{formatDate(key.createdAt)}</td>
								</tr>
							{/each}
						</tbody>
					</table>
				</div>
			{/if}
		</div>
	</Card>
</div>
