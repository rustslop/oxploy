<script lang="ts">
	import { Tabs as TabsPrimitive } from "bits-ui";
	import type { Snippet } from "svelte";

	let { value, class: className, children }: {
		value: string;
		class?: string;
		children: Snippet;
	} = $props();
</script>

<TabsPrimitive.Content
	{value}
	class="mt-2 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 {className || ''}"
>
	{@render children()}
</TabsPrimitive.Content>
