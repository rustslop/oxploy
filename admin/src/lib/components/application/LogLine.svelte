<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/docker/logs/terminal-line.tsx

  Individual log line with timestamp, type badge, and color-coded background.
  Visual parity: matches Dokploy's TerminalLine exactly — same flex layout,
  same font-mono text-xs, same colored backgrounds per type (error red, warning
  yellow, debug orange), same badge variant mapping, same timestamp formatting,
  same tooltip on the color indicator showing raw timestamp.

  Props:
    log — the parsed log line (rawTimestamp, timestamp, message)
    searchTerm — optional search term for highlighting matches
    showTimestamp — whether to display the timestamp column (default true)

  Events: none
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Badge } from "$lib/components/ui/badge/index.js";
	import {
		Tooltip,
		TooltipContent,
		TooltipProvider,
		TooltipTrigger,
	} from "$lib/components/ui/tooltip/index.js";
	import {
		type LogLine as LogLineData,
		getLogType,
		escapeRegExp,
	} from "./log-utils.js";

	// ── Props ────────────────────────────────────────────────────────────

	export interface LogLineProps {
		/** The parsed log line data */
		log: LogLineData;
		/** Optional search term to highlight in the message */
		searchTerm?: string;
		/** Whether to show the timestamp column */
		showTimestamp?: boolean;
	}

	let {
		log,
		searchTerm = "",
		showTimestamp = true,
	}: LogLineProps = $props();

	// ── Derived ──────────────────────────────────────────────────────────

	let style = $derived(getLogType(log.message));

	let formattedTime = $derived(
		log.timestamp
			? log.timestamp.toLocaleString([], {
					month: "2-digit",
					day: "2-digit",
					hour: "2-digit",
					minute: "2-digit",
					year: "2-digit",
					second: "2-digit",
				})
			: "--- No time found ---",
	);

	let bgClass = $derived(
		style.type === "error"
			? "bg-red-500/10 hover:bg-red-500/15"
			: style.type === "warning"
				? "bg-yellow-500/10 hover:bg-yellow-500/15"
				: style.type === "debug"
					? "bg-orange-500/10 hover:bg-orange-500/15"
					: "hover:bg-gray-200/50 dark:hover:bg-gray-800/50",
	);

	let highlightedHtml = $derived.by(() => {
		const text = log.message;
		// Basic HTML escaping for safe rendering
		const escaped = text
			.replace(/&/g, "&amp;")
			.replace(/</g, "&lt;")
			.replace(/>/g, "&gt;");

		if (!searchTerm) return escaped;

		const regex = new RegExp(`(${escapeRegExp(searchTerm)})`, "gi");
		return escaped.replace(
			regex,
			'<span class="bg-orange-200/80 dark:bg-orange-900/80 font-bold">$1</span>',
		);
	});
</script>

<!--
  Visual parity: matches Dokploy's TerminalLine exactly.
  Same font-mono text-xs, same flex-row gap-3, same py-2 sm:py-0.5,
  same colored backgrounds, same Badge variant mapping, same timestamp
  formatting and width, same color indicator with tooltip.
-->
<div
	class={cn(
		"font-mono text-xs flex flex-row gap-3 py-2 sm:py-0.5 group",
		bgClass,
	)}
>
	<div class="flex items-start gap-x-2">
		<!-- Color indicator with tooltip -->
		{#if log.rawTimestamp}
			<TooltipProvider delayDuration={0}>
				<Tooltip>
					<TooltipTrigger>
						<div
							class={cn("w-2 h-full flex-shrink-0 rounded-[3px]", style.color)}
						></div>
					</TooltipTrigger>
					<TooltipContent
						sideOffset={5}
						class="bg-popover border-border z-[99999]"
					>
						<pre class="text-xs text-muted-foreground break-all max-w-md whitespace-pre-wrap">{log.rawTimestamp}</pre>
					</TooltipContent>
				</Tooltip>
			</TooltipProvider>
		{:else}
			<div
				class={cn("w-2 h-full flex-shrink-0 rounded-[3px]", style.color)}
			></div>
		{/if}

		<!-- Timestamp -->
		{#if showTimestamp}
			<span
				class="select-none pl-2 text-muted-foreground w-full sm:w-40 flex-shrink-0"
			>
				{formattedTime}
			</span>
		{/if}

		<!-- Type badge -->
		<Badge variant={style.variant} class="w-14 justify-center text-[10px] px-1 py-0">
			{style.type}
		</Badge>
	</div>

	<!-- Message with optional search highlight -->
	<span class="dark:text-gray-200 font-mono text-foreground whitespace-pre-wrap break-all">
		{@html highlightedHtml}
	</span>
</div>
