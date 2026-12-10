<script lang="ts">
	import { Badge } from "$lib/components/ui/badge";
	import { cn } from "$lib/utils.js";
	import { featureMaturityOf, type FeatureMaturity } from "$lib/api/feature-maturity";

	let {
		feature,
		compact = false,
		class: className,
	}: { feature?: string; compact?: boolean; class?: string } = $props();

	let entry = $state<FeatureMaturity | null>(null);

	$effect(() => {
		entry = null;
		if (!feature) return;
		let live = true;
		featureMaturityOf(feature).then((found) => {
			if (live) entry = found;
		});
		return () => {
			live = false;
		};
	});
</script>

{#if entry && entry.maturity !== "stable"}
	<span
		class={cn("flex min-w-0 items-start gap-2", className)}
		data-maturity={entry.maturity}
		data-feature={entry.key}
		title={compact ? entry.reason : undefined}
	>
		<Badge variant={entry.maturity === "experimental" ? "outline" : "secondary"} class="shrink-0">
			{entry.maturity === "experimental" ? "Experimental" : "Beta"}
		</Badge>
		{#if !compact}
			<span class="text-xs leading-5 text-muted-foreground">{entry.reason}</span>
		{/if}
	</span>
{/if}
