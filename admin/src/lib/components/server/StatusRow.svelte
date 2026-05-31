<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/servers/gpu-support.tsx (StatusRow component)
  //!
  //! A single status check row displaying a label and pass/fail status.
  //! Used in the server validation panel to show Docker, Swarm, network, etc. checks.
  //!
  //! Visual parity: matches Dokploy's StatusRow exactly:
  //!   - "flex items-center justify-between" row layout
  //!   - Label on left, status description + icon on right
  //!   - Green CheckCircle2 for enabled, red XCircle for disabled
  //!   - "text-sm" for label and description, "text-muted-foreground" for value display
-->
<script lang="ts">
	import { CheckCircle2, XCircle } from "lucide-svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface StatusRowProps {
		/** Label for the status check (e.g. "Docker Installed") */
		label: string;
		/** Whether the check passed */
		isEnabled?: boolean;
		/** Optional description shown next to the icon */
		description?: string;
		/** Optional static value display (disables icon when set) */
		value?: string | number;
		/** Whether to show the pass/fail icon (default true) */
		showIcon?: boolean;
	}

	let {
		label,
		isEnabled = false,
		description,
		value,
		showIcon = true,
	}: StatusRowProps = $props();
</script>

<!--
  Visual parity: matches Dokploy's StatusRow layout exactly.
  Same "flex items-center justify-between" row, same text sizing,
  same green/red color scheme for status indicators.
-->
<div class="flex items-center justify-between">
	<span class="text-sm">{label}</span>
	<div class="flex items-center gap-2">
		{#if showIcon}
			<span class="text-sm {isEnabled ? 'text-green-500' : 'text-red-500'}">
				{description || (isEnabled ? "Installed" : "Not Installed")}
			</span>
			{#if isEnabled}
				<CheckCircle2 class="size-4 text-green-500" />
			{:else}
				<XCircle class="size-4 text-red-500" />
			{/if}
		{:else}
			<span class="text-sm text-muted-foreground">{value}</span>
		{/if}
	</div>
</div>
