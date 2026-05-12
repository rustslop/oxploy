<script lang="ts">
	import { Tabs as TabsPrimitive } from "bits-ui";
	import type { Snippet } from "svelte";

	let { class: className, children }: {
		class?: string;
		children: Snippet;
	} = $props();
</script>

<TabsPrimitive.List
	class="inline-flex h-9 items-center justify-center rounded-lg bg-muted p-1 text-muted-foreground {className || ''}"
>
	{@render children()}
</TabsPrimitive.List>
