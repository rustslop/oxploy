<script lang="ts">
	// Fallback route component: svelte-spa-router's Router does not catch
	// `asyncComponent` rejections, so App.svelte routes failed chunk fetches
	// (e.g. a stale hashed chunk after `install.sh update` emptied dist/)
	// here instead of leaving a blank pane + an unhandled rejection.
	import { RefreshCw } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";

	const reload = () => window.location.reload();
</script>

<div class="flex min-h-[50vh] w-full flex-col items-center justify-center gap-4 bg-background p-8 text-center text-foreground">
	<div>
		<p class="text-sm font-medium">App updated — reload</p>
		<p class="mt-1 text-xs text-muted-foreground">
			A newer version of the app is available. Reload to pick it up.
		</p>
	</div>
	<Button onclick={reload}>
		<RefreshCw class="size-3.5" />
		Reload
	</Button>
</div>
