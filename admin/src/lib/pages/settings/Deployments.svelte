<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { AlertTriangle, Server } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { serverSettingsApi, serversApi } from "$lib/api/client";

	const MAX_CONCURRENCY = 100;

	const servers = useQuery(() => serversApi.list());

	// The backend exposes no GET for the current concurrency values (the
	// PATCH responses return them) — inputs start at the documented default 1
	// and display the value returned after each save.
	let globalValue = $state("1");
	let globalSaved = $state<number | null>(null);
	let serverValues = $state<Record<string, string>>({});

	const globalMut = useMutation(
		(n: number) => serverSettingsApi.updateBuildsConcurrency(n),
		{ onSuccess: (r) => (globalSaved = r.buildsConcurrency) },
	);

	const serverMut = useMutation(
		({ id, n }: { id: string; n: number }) => serversApi.updateBuildsConcurrency(id, n),
	);

	function clamp(n: number): number {
		return Math.min(MAX_CONCURRENCY, Math.max(1, n));
	}

	function saveGlobal() {
		const parsed = clamp(Number.parseInt(globalValue, 10) || 1);
		globalValue = String(parsed);
		globalMut.mutate(parsed);
	}

	function saveServer(id: string) {
		const parsed = clamp(Number.parseInt(serverValues[id] ?? "1", 10) || 1);
		serverValues[id] = String(parsed);
		serverMut.mutate({ id, n: parsed });
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-1">
				<h1 class="text-2xl font-semibold tracking-tight">Concurrent Builds</h1>
				<p class="text-sm text-muted-foreground">
					Configure how many deployments can build at the same time on each server. Builds of the same service are always serialized.
				</p>
			</div>

			<div class="rounded-lg border bg-amber-50 border-amber-200 text-amber-800 px-4 py-3 text-sm flex items-start gap-2">
				<AlertTriangle class="size-4 mt-0.5 shrink-0" />
				<span>
					Running multiple builds at once increases CPU, memory and disk usage on each server. Each concurrent build runs its own builder and image build, so set this based on the resources the machine can handle — too high a value can exhaust memory and make deployments fail.
				</span>
			</div>

			<div class="flex flex-col gap-2">
				<p class="text-sm font-medium text-muted-foreground">Oxploy Server</p>
				<div class="flex flex-col gap-3 rounded-lg border p-3">
					<div class="flex flex-row items-center justify-between gap-4">
						<div class="space-y-0.5">
							<div class="flex items-center gap-2">
								<p class="text-sm font-medium">Oxploy Server</p>
								<span class="text-xs text-muted-foreground rounded border px-1.5 py-0.5">local host</span>
							</div>
							{#if globalSaved !== null}
								<p class="text-xs text-muted-foreground">Saved: {globalSaved}</p>
							{/if}
						</div>
						<div class="flex items-center gap-2">
							<Input type="number" min="1" max={MAX_CONCURRENCY} class="w-20" bind:value={globalValue} aria-label="Global builds concurrency" />
							<Button size="sm" variant="outline" onclick={saveGlobal} disabled={globalMut.isPending}>
								{globalMut.isPending ? "Saving..." : "Save"}
							</Button>
						</div>
					</div>
					{#if globalMut.error}
						<p class="text-xs text-red-600">{globalMut.error}</p>
					{/if}
				</div>
			</div>

			<div class="flex flex-col gap-2">
				<p class="text-sm font-medium text-muted-foreground">Remote Servers</p>
				{#if servers.isLoading}
					<div class="animate-pulse flex flex-col gap-3">
						{#each Array(2) as _}
							<div class="h-16 bg-muted rounded-lg"></div>
						{/each}
					</div>
				{:else if !servers.data?.length}
					<div class="rounded-lg border p-6 flex flex-col items-center gap-2 text-center">
						<Server class="size-6 text-muted-foreground/40" />
						<p class="text-sm text-muted-foreground">No remote servers configured.</p>
					</div>
				{:else}
					<div class="flex flex-col gap-3">
						{#each servers.data as server (server.id)}
							<div class="flex flex-col gap-3 rounded-lg border p-3">
								<div class="flex flex-row items-center justify-between gap-4">
									<div class="space-y-0.5">
										<div class="flex items-center gap-2">
											<p class="text-sm font-medium">{server.name}</p>
											<span class="text-xs text-muted-foreground rounded border px-1.5 py-0.5">{server.ip_address}</span>
										</div>
									</div>
									<div class="flex items-center gap-2">
										<Input
											type="number"
											min="1"
											max={MAX_CONCURRENCY}
											class="w-20"
											value={serverValues[server.id] ?? "1"}
											oninput={(e) => (serverValues[server.id] = (e.target as HTMLInputElement).value)}
											aria-label="Builds concurrency for {server.name}"
										/>
										<Button
											size="sm"
											variant="outline"
											onclick={() => saveServer(server.id)}
											disabled={serverMut.isPending}
										>
											{serverMut.isPending ? "Saving..." : "Save"}
										</Button>
									</div>
								</div>
								{#if serverMut.error}
									<p class="text-xs text-red-600">{serverMut.error}</p>
								{/if}
							</div>
						{/each}
					</div>
				{/if}
			</div>
		</div>
	</Card>
</div>
