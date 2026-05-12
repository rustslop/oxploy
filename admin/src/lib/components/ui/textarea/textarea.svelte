<script lang="ts">
	import { tv } from "tailwind-variants";

	const textareaVariants = tv({
		base: "flex min-h-[60px] w-full rounded-md border border-input bg-transparent px-3 py-2 text-sm shadow-sm placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50",
	});

	let { class: className, value = $bindable(""), ...restProps }: { class?: string; value?: string; [key: string]: any } = $props();
</script>

<textarea class={textareaVariants({ class: className })} bind:value {...restProps}></textarea>
