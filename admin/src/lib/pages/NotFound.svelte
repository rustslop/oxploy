<script lang="ts">
	// J-53: the SPA `*` fallback used to render the Login page — inside the
	// dashboard chrome when signed in. This is a real 404 page instead.
	import { push } from "svelte-spa-router";
	import { Button } from "$lib/components/ui/button";
	import { Compass } from "lucide-svelte";

	document.title = "Page Not Found — Oxploy";
</script>

<div class="w-full">
	<div class="rounded-xl border bg-background shadow-md flex flex-col items-center justify-center gap-4 py-24 text-center px-6">
		<Compass class="size-10 text-muted-foreground/40" />
		<div class="space-y-1">
			<h1 class="text-2xl font-semibold tracking-tight">404</h1>
			<p class="text-sm text-muted-foreground">
				The page you are looking for does not exist or has been moved.
			</p>
		</div>
		<Button onclick={() => push("/dashboard")}>Back to Dashboard</Button>
	</div>
</div>
