<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/home/show-home.tsx (StatusListCard inner component)
  //!
  //! Visual parity: matches Dokploy's StatusListCard exactly:
  //!   - "rounded-xl border bg-background p-5 min-h-[140px] flex flex-col gap-3"
  //!   - "text-xs uppercase tracking-wider text-muted-foreground" label
  //!   - Status dots: "size-2 rounded-full shrink-0" with color classes
  //!   - "font-semibold tabular-nums w-8" count, "text-muted-foreground" label
-->
<script lang="ts">
	export interface StatusItem {
		/** Tailwind class for the status dot (e.g. "bg-emerald-500") */
		dotClass: string;
		/** Display label for the status (e.g. "running") */
		label: string;
		/** Numeric count */
		count: number;
	}

	export interface StatusListCardProps {
		/** Card heading label (e.g. "Status") */
		label: string;
		/** List of status items with dot color, label, and count */
		items: StatusItem[];
	}

	let {
		label,
		items,
	}: StatusListCardProps = $props();
</script>

<div class="rounded-xl border bg-background p-5 min-h-[140px] flex flex-col gap-3">
	<span class="text-xs uppercase tracking-wider text-muted-foreground">
		{label}
	</span>
	<ul class="flex flex-col gap-1.5">
		{#each items as item (item.label)}
			<li class="flex items-center gap-2.5 text-sm">
				<span
					class="size-2 rounded-full shrink-0 {item.dotClass}"
					aria-hidden="true"
				></span>
				<span class="font-semibold tabular-nums w-8">{item.count}</span>
				<span class="text-muted-foreground">{item.label}</span>
			</li>
		{/each}
	</ul>
</div>
