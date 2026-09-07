<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { ArrowLeftRight, Plus, RefreshCw, Trash2, Loader2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Badge } from "$lib/components/ui/badge";
	import {
		Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger, DialogClose,
	} from "$lib/components/ui/dialog";
	import { redirectsApi, applicationsApi, type Redirect, type Application } from "$lib/api/client";

	// Plan task 11 — redirects management (proxy-domains task 7 routes).
	const redirects = useQuery(() => redirectsApi.list());
	const apps = useQuery(() => applicationsApi.list());

	let createOpen = $state(false);
	let newRegex = $state("");
	let newReplacement = $state("");
	let newPermanent = $state(false);
	let newAppId = $state("");

	const createMut = useMutation(
		() =>
			redirectsApi.create({
				regex: newRegex.trim(),
				replacement: newReplacement.trim(),
				permanent: newPermanent,
				application_id: newAppId,
			}),
		{
			onSuccess: () => {
				createOpen = false;
				newRegex = "";
				newReplacement = "";
				newPermanent = false;
				newAppId = "";
				redirects.refetch();
			},
		},
	);

	const deleteMut = useMutation(
		(id: string) => redirectsApi.delete(id),
		{ onSuccess: () => redirects.refetch() },
	);

	const regenMut = useMutation(
		(id: string) => redirectsApi.generateConfig(id),
	);

	function appName(id: string, list: Application[] | null): string {
		return list?.find((a) => a.id === id)?.name ?? id;
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl max-w-5xl mx-auto">
		<div class="rounded-xl bg-background shadow-md">
			<div class="flex flex-wrap items-center justify-between gap-4 p-6">
				<div class="flex-1 p-0 flex flex-col gap-1.5">
					<h1 class="text-xl font-semibold flex flex-row gap-2">
						<ArrowLeftRight class="size-6 text-muted-foreground self-center" />
						Redirects
					</h1>
					<p class="text-sm text-muted-foreground">
						Regex → replacement redirects applied as Traefik redirectRegex middlewares on each application.
					</p>
				</div>
				<Dialog open={createOpen} onOpenChange={(v) => createOpen = v}>
					<DialogTrigger>
						<Button>
							<Plus class="size-4" />
							Add Redirect
						</Button>
					</DialogTrigger>
					<DialogContent class="sm:max-w-md">
						<DialogHeader>
							<DialogTitle>Add Redirect</DialogTitle>
							<DialogDescription>Applied to the live proxy config immediately.</DialogDescription>
						</DialogHeader>
						<div class="flex flex-col gap-4 py-4">
							<div class="flex flex-col gap-2">
								<Label for="redir-app">Application</Label>
								<select
									id="redir-app"
									class="dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 h-8 rounded-lg border bg-transparent px-2.5 py-1 text-base transition-colors md:text-sm w-full min-w-0 outline-none"
									bind:value={newAppId}
								>
									<option value="">Select an application…</option>
									{#each apps.data ?? [] as app (app.id)}
										<option value={app.id}>{app.name}</option>
									{/each}
								</select>
							</div>
							<div class="flex flex-col gap-2">
								<Label for="redir-regex">Regex</Label>
								<Input id="redir-regex" placeholder="^https?://old.example.com/(.*)" bind:value={newRegex} class="font-mono text-xs" />
							</div>
							<div class="flex flex-col gap-2">
								<Label for="redir-repl">Replacement</Label>
								<Input id="redir-repl" placeholder="https://new.example.com/${1}" bind:value={newReplacement} class="font-mono text-xs" />
							</div>
							<label class="flex items-center gap-2 text-sm">
								<input type="checkbox" class="accent-primary" bind:checked={newPermanent} />
								Permanent (308)
							</label>
						</div>
						<DialogFooter>
							<DialogClose>
								<Button variant="outline">Cancel</Button>
							</DialogClose>
							<Button onclick={() => createMut.mutate(undefined)} disabled={!newRegex.trim() || !newReplacement.trim() || !newAppId || createMut.isPending}>
								{createMut.isPending ? "Adding..." : "Add"}
							</Button>
						</DialogFooter>
					</DialogContent>
				</Dialog>
			</div>

			<div class="flex flex-col gap-4 py-8 px-6 border-t">
				{#if redirects.isLoading}
					<div class="flex flex-row gap-2 items-center justify-center text-sm text-muted-foreground min-h-[25vh]">
						<span>Loading...</span>
						<Loader2 class="animate-spin size-4" />
					</div>
				{:else if redirects.data?.length === 0}
					<div class="flex flex-col items-center gap-3 min-h-[25vh] justify-center">
						<ArrowLeftRight class="size-8 self-center text-muted-foreground" />
						<span class="text-base text-muted-foreground text-center">No redirects configured</span>
					</div>
				{:else}
					<div class="rounded-md border overflow-x-auto">
						<table class="w-full caption-bottom text-sm">
							<thead class="[&_tr]:border-b">
								<tr class="border-t bg-muted/50 font-medium [&>tr]:last:border-b-0">
									<th class="h-12 px-4 text-left align-middle font-medium whitespace-nowrap text-foreground">Application</th>
									<th class="h-12 px-4 text-left align-middle font-medium whitespace-nowrap text-foreground">Regex</th>
									<th class="h-12 px-4 text-left align-middle font-medium whitespace-nowrap text-foreground">Replacement</th>
									<th class="h-12 px-4 text-left align-middle font-medium whitespace-nowrap text-foreground">Type</th>
									<th class="h-12 px-4 text-right align-middle font-medium whitespace-nowrap text-foreground">Actions</th>
								</tr>
							</thead>
							<tbody class="[&_tr:last-child]:border-0">
								{#each redirects.data ?? [] as redirect (redirect.id)}
									<tr class="border-b transition-colors hover:bg-muted/50">
										<td class="p-4 align-middle whitespace-nowrap font-medium">{appName(redirect.application_id, apps.data ?? null)}</td>
										<td class="p-4 align-middle whitespace-nowrap font-mono text-xs text-muted-foreground">{redirect.regex}</td>
										<td class="p-4 align-middle whitespace-nowrap font-mono text-xs text-muted-foreground">{redirect.replacement}</td>
										<td class="p-4 align-middle whitespace-nowrap">
											<Badge variant="outline">{redirect.permanent ? "308" : "302"}</Badge>
										</td>
										<td class="p-4 align-middle whitespace-nowrap text-right">
											<div class="flex justify-end gap-1">
												<Button variant="ghost" size="icon" class="h-8 w-8" onclick={() => regenMut.mutate(redirect.id)} disabled={regenMut.isPending} aria-label="Regenerate proxy config" title="Regenerate config">
													<RefreshCw class="size-4" />
												</Button>
												<Button variant="ghost" size="icon" class="h-8 w-8 text-muted-foreground hover:bg-red-500/10 hover:text-red-500" onclick={() => deleteMut.mutate(redirect.id)} aria-label="Delete redirect" title="Delete">
													<Trash2 class="size-4" />
												</Button>
											</div>
										</td>
									</tr>
								{/each}
							</tbody>
						</table>
					</div>
				{/if}
			</div>
		</div>
	</Card>
</div>
