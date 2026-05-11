<script lang="ts">
	import { cn } from "$lib/utils.js";

	let { class: className = "size-14", ...restProps }: { class?: string } = $props();
</script>

<svg
	xmlns="http://www.w3.org/2000/svg"
	viewBox="0 0 24 24"
	fill="currentColor"
	class={cn("fill-primary", className)}
	{...restProps}
>
	<path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10" />
	<path
		fill="none"
		stroke="currentColor"
		stroke-width="1.5"
		stroke-linecap="round"
		stroke-linejoin="round"
		class="stroke-background"
		d="m9 12 2 2 4-4"
	/>
</svg>
