<script lang="ts">
	import { BookOpen, ExternalLink, Loader2, RefreshCw } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "$lib/components/ui/card";

	let specUrl = $state("/api/v1/settings/openapi");
	let loading = $state(true);
	let error = $state<string | null>(null);

	async function handleIframeLoad() {
		loading = false;
		error = null;
	}

	async function handleIframeError() {
		loading = false;
		error = "Failed to load the API documentation. The server may not be running or the OpenAPI endpoint may not be available.";
	}

	function handleReload() {
		loading = true;
		error = null;
		// Force iframe reload
		const iframe = document.querySelector("iframe") as HTMLIFrameElement | null;
		if (iframe) {
			iframe.src = specUrl;
		}
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-4 h-full">
			<div class="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
				<div>
					<h1 class="text-2xl font-semibold tracking-tight flex items-center gap-2">
						<BookOpen class="size-6 text-muted-foreground" />
						API Documentation
					</h1>
					<p class="text-sm text-muted-foreground">
						Interactive OpenAPI/Swagger documentation for all REST endpoints.
					</p>
				</div>
				<div class="flex items-center gap-2">
					<Button variant="outline" size="sm" onclick={handleReload}>
						<RefreshCw class="size-3.5" />
						Reload
					</Button>
					<Button variant="outline" size="sm" onclick={() => window.open(specUrl, "_blank")}>
						<ExternalLink class="size-3.5" />
						Open Raw
					</Button>
				</div>
			</div>

			<div class="flex-1 relative rounded-lg border overflow-hidden min-h-[70vh]">
				{#if loading}
					<div class="absolute inset-0 flex items-center justify-center bg-muted/30 z-10">
						<span class="text-sm text-muted-foreground flex flex-row gap-3 items-center">
							Loading API documentation...
							<Loader2 class="size-4 animate-spin" />
						</span>
					</div>
				{/if}

				{#if error}
					<div class="absolute inset-0 flex flex-col items-center justify-center gap-4 bg-muted/30 z-10">
						<BookOpen class="size-12 text-muted-foreground/40" />
						<p class="text-sm text-muted-foreground max-w-md text-center">{error}</p>
						<Button variant="outline" size="sm" onclick={handleReload}>
							<RefreshCw class="size-3.5" />
							Try Again
						</Button>
					</div>
				{/if}

				<iframe
					src={specUrl}
					class="w-full h-full border-0"
					title="API Documentation"
					onload={handleIframeLoad}
					onerror={handleIframeError}
				></iframe>
			</div>
		</div>
	</Card>
</div>
