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
	import { Plus, MoreVertical, Trash2, KeyRound, Wand2 } from "lucide-svelte";
	import { sshKeysApi, type SshKey } from "$lib/api/client";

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

	// plan task 19 — generate an ed25519 keypair server-side
	// (proxy-domains task 10); the private key is encrypted at rest.
	let genName = $state("");
	let genDescription = $state("");
	let generateOpen = $state(false);
	let isGenerating = $state(false);

	async function handleGenerate() {
		if (!genName.trim()) return;
		isGenerating = true;
		try {
			await sshKeysApi.generate({
				name: genName.trim(),
				description: genDescription.trim() || undefined,
			});
			generateOpen = false;
			genName = "";
			genDescription = "";
			await keys.refetch();
		} catch (e) {
			console.error("Failed to generate SSH key:", e);
		} finally {
			isGenerating = false;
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
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex items-center justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">SSH Keys</h1>
				<div class="flex items-center gap-2">
					<Dialog open={generateOpen} onOpenChange={(v) => generateOpen = v}>
						<DialogTrigger>
							<Button variant="outline">
								<Wand2 class="size-4" />
								Generate Key
							</Button>
						</DialogTrigger>
						<DialogContent class="sm:max-w-md">
							<DialogHeader>
								<DialogTitle>Generate SSH Key</DialogTitle>
								<DialogDescription>Generates an ed25519 keypair. The private key is encrypted at rest and managed by Oxploy.</DialogDescription>
							</DialogHeader>
							<div class="flex flex-col gap-4 py-4">
								<div class="flex flex-col gap-2">
									<Label for="gen-key-name">Name</Label>
									<Input id="gen-key-name" placeholder="build-server" bind:value={genName} />
								</div>
								<div class="flex flex-col gap-2">
									<Label for="gen-key-desc">Description (optional)</Label>
									<Input id="gen-key-desc" bind:value={genDescription} />
								</div>
							</div>
							<DialogFooter>
								<DialogClose>
									<Button variant="outline">Cancel</Button>
								</DialogClose>
								<Button onclick={handleGenerate} disabled={!genName.trim() || isGenerating}>
									{isGenerating ? "Generating..." : "Generate"}
								</Button>
							</DialogFooter>
						</DialogContent>
					</Dialog>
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
								<th class="text-right px-5 py-3 font-medium text-muted-foreground"></th>
							</tr>
						</thead>
						<tbody class="divide-y">
							{#each keys.data as key (key.id)}
								<tr class="hover:bg-muted/40 transition-colors">
									<td class="px-5 py-3">
										<div class="flex items-center gap-3">
											<KeyRound class="size-4 text-muted-foreground" />
											<span class="font-medium">{key.name}</span>
										</div>
									</td>
									<td class="px-5 py-3 text-muted-foreground">{key.description ?? "—"}</td>
									<td class="px-5 py-3 text-muted-foreground">{key.last_used_at ? formatDate(key.last_used_at) : "Never"}</td>
									<td class="px-5 py-3 text-muted-foreground">{formatDate(key.created_at)}</td>
									<td class="px-5 py-3 text-right">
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
