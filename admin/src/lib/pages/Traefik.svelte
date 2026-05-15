<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { FileCode2, AlertCircle, RefreshCw } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card, CardHeader, CardTitle, CardDescription } from "$lib/components/ui/card";
	import { Skeleton } from "$lib/components/ui/skeleton";

	// ── State ────────────────────────────────────────────────────────────

	let selectedFile = $state<string | null>(null);
	let fileContent = $state<string>("");

	const traefikFile = useQuery(() => fetchTraefikFile());

	// ── Fetch ────────────────────────────────────────────────────────────

	async function fetchTraefikFile(): Promise<string> {
		const res = await fetch("/api/v1/settings/traefik-file?path=traefik.yml", { credentials: "include" });
		if (!res.ok) {
			throw new Error("Failed to fetch Traefik configuration");
		}
		const data = await res.json();
		return data.config ?? "";
	}

	$effect(() => {
		if (traefikFile.data) {
			fileContent = traefikFile.data;
			selectedFile = "traefik.yml";
		}
	});

	function handleRefresh() {
		traefikFile.refetch();
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">

			<!-- Header -->
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<div class="flex items-center gap-2.5">
					<FileCode2 class="size-5 text-muted-foreground" />
					<div>
						<h1 class="text-3xl font-semibold tracking-tight">Traefik</h1>
						<p class="text-sm text-muted-foreground mt-0.5">
							View Traefik dynamic configuration files
						</p>
					</div>
				</div>

				<Button variant="outline" size="sm" class="gap-2" onclick={handleRefresh}>
					<RefreshCw class="size-3.5" />
					Refresh
				</Button>
			</div>

			<!-- File content -->
			{#if traefikFile.isLoading}
				<div class="flex flex-col gap-4">
					<div class="flex items-center gap-3 px-4 py-2 border-b bg-muted/30">
						<Skeleton class="h-4 w-24 rounded" />
					</div>
					<div class="flex flex-col gap-2 p-4">
						{#each Array(12) as _}
							<Skeleton class="h-4 w-full rounded" />
						{/each}
					</div>
				</div>
			{:else if traefikFile.error}
				<div class="min-h-[400px] flex flex-col items-center justify-center gap-3 text-center text-sm text-muted-foreground p-10">
					<AlertCircle class="size-8 text-red-500 opacity-60" />
					<span>Failed to load Traefik configuration.</span>
					<span class="text-xs">{traefikFile.error}</span>
					<Button variant="outline" size="sm" onclick={handleRefresh}>Retry</Button>
				</div>
			{:else}
				<div class="rounded-xl border overflow-hidden flex-1">
					<!-- File tab -->
					<div class="flex items-center gap-2 px-4 py-2 border-b bg-muted/30">
						<FileCode2 class="size-4 text-muted-foreground" />
						<span class="text-sm font-medium">{selectedFile}</span>
					</div>

					<!-- YAML content -->
					<div class="overflow-auto max-h-[65vh]">
						<pre class="p-4 text-sm font-mono leading-relaxed text-foreground whitespace-pre-wrap break-words">{fileContent || "No configuration file found."}</pre>
					</div>
				</div>
			{/if}

		</div>
	</Card>
</div>
