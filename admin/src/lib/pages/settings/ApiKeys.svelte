<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { KeyRound, Plus, Copy, Check, Ban, Trash2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import {
		Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger, DialogClose,
	} from "$lib/components/ui/dialog";
	import { apiKeysApi, type CreatedApiKey } from "$lib/api/client";

	const keys = useQuery(() => apiKeysApi.list());

	let createOpen = $state(false);
	let newName = $state("");
	let newExpiryDays = $state("");
	let created: CreatedApiKey | null = $state(null);
	let copied = $state(false);

	const createMut = useMutation(
		() =>
			apiKeysApi.create({
				name: newName.trim() || undefined,
				expires_in_days: newExpiryDays.trim() ? Number(newExpiryDays) : undefined,
			}),
		{
			onSuccess: (key) => {
				created = key;
				keys.refetch();
			},
		},
	);

	const revokeMut = useMutation(
		(id: string) => apiKeysApi.revoke(id),
		{ onSuccess: () => keys.refetch() },
	);

	const deleteMut = useMutation(
		(id: string) => apiKeysApi.delete(id),
		{ onSuccess: () => keys.refetch() },
	);

	function resetCreate() {
		createOpen = false;
		created = null;
		newName = "";
		newExpiryDays = "";
	}

	async function copyKey(key: string) {
		try {
			await navigator.clipboard.writeText(key);
			copied = true;
			setTimeout(() => (copied = false), 2000);
		} catch (e) {
			console.error("Failed to copy API key", e);
		}
	}

	function formatDate(value: string | null): string {
		if (!value) return "-";
		return new Date(value).toLocaleDateString(undefined, { year: "numeric", month: "short", day: "numeric" });
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex items-center justify-between">
				<div class="flex flex-col gap-1">
					<h1 class="text-2xl font-semibold tracking-tight">API Keys</h1>
					<p class="text-sm text-muted-foreground">
						Create and manage API keys for programmatic access to the Oxploy API.
					</p>
				</div>
				<Dialog open={createOpen} onOpenChange={(v) => { createOpen = v; if (!v) resetCreate(); }}>
					<DialogTrigger>
						<Button>
							<Plus class="size-4" />
							Create API Key
						</Button>
					</DialogTrigger>
					<DialogContent class="sm:max-w-md">
						<DialogHeader>
							<DialogTitle>Create API Key</DialogTitle>
							<DialogDescription>
								Generate a new API key. The full key is shown only once — copy it before closing.
							</DialogDescription>
						</DialogHeader>
						{#if created}
							<div class="flex flex-col gap-3 py-4">
								<div class="rounded-lg border bg-muted/40 p-3 font-mono text-xs break-all">
									{created.key}
								</div>
								<Button variant="outline" onclick={() => copyKey(created!.key)}>
									{#if copied}
										<Check class="size-4" />
										Copied
									{:else}
										<Copy class="size-4" />
										Copy key
									{/if}
								</Button>
								<Button onclick={resetCreate}>Done</Button>
							</div>
						{:else}
							<div class="flex flex-col gap-4 py-4">
								<div class="flex flex-col gap-2">
									<Label for="apikey-name">Name</Label>
									<Input id="apikey-name" placeholder="ci-pipeline" bind:value={newName} />
								</div>
								<div class="flex flex-col gap-2">
									<Label for="apikey-expiry">Expires in (days, optional)</Label>
									<Input id="apikey-expiry" type="number" placeholder="30" bind:value={newExpiryDays} />
								</div>
							</div>
							<DialogFooter>
								<DialogClose>
									<Button variant="outline">Cancel</Button>
								</DialogClose>
								<Button onclick={() => createMut.mutate()} disabled={createMut.isPending}>
									{createMut.isPending ? "Creating..." : "Create"}
								</Button>
							</DialogFooter>
						{/if}
					</DialogContent>
				</Dialog>
			</div>

			{#if keys.isLoading}
				<div class="animate-pulse flex flex-col gap-3">
					{#each Array(3) as _}
						<div class="h-16 bg-muted rounded-lg"></div>
					{/each}
				</div>
			{:else if !keys.data?.length}
				<div class="flex flex-col items-center justify-center gap-4 py-20 text-center">
					<KeyRound class="size-10 text-muted-foreground/40" />
					<p class="text-sm text-muted-foreground">No API keys yet.</p>
				</div>
			{:else}
				<div class="rounded-xl border overflow-hidden">
					<div class="grid grid-cols-[1fr_140px_140px_140px_120px] gap-4 px-5 py-3 border-b text-xs text-muted-foreground font-medium uppercase tracking-wider bg-muted/40">
						<span>Name</span>
						<span>Prefix</span>
						<span>Created</span>
						<span>Expires</span>
						<span class="text-right">Actions</span>
					</div>
					<div class="divide-y">
						{#each keys.data as key (key.id)}
							<div class="grid grid-cols-[1fr_140px_140px_140px_120px] gap-4 px-5 py-3.5 items-center hover:bg-muted/40 transition-colors">
								<span class="text-sm font-medium truncate">{key.name ?? "-"}</span>
								<span class="text-sm text-muted-foreground font-mono truncate">{key.prefix ?? "-"}...</span>
								<span class="text-sm text-muted-foreground">{formatDate(key.created_at)}</span>
								<span class="text-sm text-muted-foreground">
									{#if key.expires_at}
										{formatDate(key.expires_at)}
									{:else}
										Never
									{/if}
								</span>
								<span class="flex justify-end gap-1">
									{#if key.enabled}
										<Button
											variant="ghost"
											size="icon"
											class="size-8"
											disabled={revokeMut.isPending}
											onclick={() => revokeMut.mutate(key.id)}
											aria-label="Revoke API key"
											title="Revoke"
										>
											<Ban class="size-4 text-red-500" />
										</Button>
									{/if}
									<Button
										variant="ghost"
										size="icon"
										class="size-8"
										disabled={deleteMut.isPending}
										onclick={() => deleteMut.mutate(key.id)}
										aria-label="Delete API key"
										title="Delete"
									>
										<Trash2 class="size-4 text-destructive" />
									</Button>
								</span>
							</div>
						{/each}
					</div>
				</div>
			{/if}
		</div>
	</Card>
</div>
