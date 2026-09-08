<script lang="ts">
	// Placeholder shown by svelte-spa-router's `wrap(loadingComponent)` while
	// a lazy route chunk is being fetched.
	import { Loader2 } from "lucide-svelte";
</script>

<div class="flex min-h-[50vh] w-full items-center justify-center bg-background text-foreground">
	<Loader2 class="size-6 animate-spin text-muted-foreground" aria-hidden="true" />
	<span class="sr-only">Loading…</span>
</div>
