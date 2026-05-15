<script lang="ts">
	import { Tabs as TabsPrimitive } from "bits-ui";
	import type { Snippet } from "svelte";

	let { value = $bindable(""), class: className, children }: {
		value?: string;
		class?: string;
		children: Snippet;
	} = $props();
</script>

<TabsPrimitive.Root
	value={value}
	onValueChange={(v: string) => value = v}
	class={className}
>
	{@render children()}
</TabsPrimitive.Root>
